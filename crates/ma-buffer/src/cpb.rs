//! CPB déclaré par un HRD (H.264 §C.1 et §C.3, H.265 §C.2 et §C.4), un test à la fois.
//!
//! L'annexe C calcule avec des valeurs réelles, sans arrondi : ici, le temps se compte dans une unité où
//! 1/90 000 s, la durée d'un bit et le tick d'horloge sont entiers. Aucune tolérance n'est donc ajoutée,
//! et un bit de trop se voit.

use std::collections::VecDeque;

use ma_core::facts::HrdRate;
use ma_core::{
    BufferingPeriod, InitialDelay, MAX_START_WAIT, Rational, TICKS_PER_SECOND, UnjudgedWhy,
};

use crate::wire::{Wire, open, seal, wire};
use crate::{Buf, MAX_WAITING, NoModel, Sink, messages};

/// Unités de [`HrdTimes`] par tick de 27 MHz.
pub const HRD_UNITS: i128 = 1 << 20;

/// Un des tests de conformité : HRD NAL (tous les octets, type II) ou VCL (type I), et `SchedSelIdx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HrdTest {
    pub nal: bool,
    pub index: u8,
}

/// Paramètres d'un test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpbParams {
    pub test: HrdTest,
    pub rate: HrdRate,
    /// Tick d'horloge, en secondes : `num_units_in_tick` / `time_scale` ; `None` s'il n'est pas déclaré.
    pub tick: Option<Rational>,
    /// Longueur en bits de `cpb_removal_delay` (H.264) ou d'`au_cpb_removal_delay_minus1` (HEVC).
    pub delay_bits: u8,
    /// `low_delay_hrd_flag`.
    pub low_delay: bool,
}

wire!(HrdTest { nal, index });
wire!(HrdRate {
    bit_rate,
    cpb_size,
    cbr
});
wire!(Rational { num, den });
wire!(CpbParams {
    test,
    rate,
    tick,
    delay_bits,
    low_delay
});

/// Access unit, avec ses SEI. Une paire de champs H.264 en fait deux.
#[derive(Debug, Clone, Copy, Default)]
pub struct HrdAu<'a> {
    pub decode_idx: u32,
    /// Instant de décodage sur l'axe du flux, en ticks de 27 MHz, porté ou déduit. Il ne sert qu'à borner
    /// l'attente de la première `buffering_period` ; `None` : cette attente n'est pas excusée.
    pub time: Option<i64>,
    /// Tous ses octets, et ses unités VCL et de remplissage, en bits.
    pub nal_bits: u64,
    pub vcl_bits: u64,
    /// De combien `nal_bits` peut se tromper, dans un sens ou dans l'autre ; 0 dans un TS ou un ES. En
    /// MP4, des longueurs remplacent les codes de début, et les jeux de paramètres peuvent être ailleurs.
    pub nal_slack: u64,
    /// `buffering_period`, si elle en porte un.
    pub buffering: Option<&'a BufferingPeriod>,
    /// `cpb_removal_delay` (H.264), `au_cpb_removal_delay_minus1` + 1 (HEVC), tel que codé.
    pub removal_delay: Option<u32>,
    pub output_delay: Option<u32>,
    /// HEVC : `TemporalId` > 0, ou image RASL, RADL ou SLNR ; elle ne sert pas de référence aux délais
    /// suivants (`prevNonDiscardablePic`). Toujours faux en H.264.
    pub discardable: bool,
    /// HEVC : `BLA_W_RADL` ou `BLA_N_LP`. Les délais alternatifs s'appliquent s'ils sont écrits (§C.2.3).
    pub bla_without_rasl: bool,
}

/// Instants d'une access unit, en 1/[`HRD_UNITS`] de tick de 27 MHz, arrondis vers le bas, depuis
/// l'entrée du premier bit de celle qui initialise le HRD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HrdTimes {
    /// Entrée de son premier et de son dernier bits.
    pub arrival: (i128, i128),
    /// Retrait nominal : celui que désigne le DTS (H.222.0 §2.4.3.7).
    pub nominal: i128,
    /// Retrait : plus tardif que `nominal` si l'image n'est pas entière, en faible délai (C-11, C-13).
    pub removal: i128,
    /// Sortie du DPB après ce retrait (C-12, C-15 en HEVC) ; `None` sans son délai.
    pub output: Option<i128>,
    /// En faible délai, la taille exacte de l'image, inconnue, peut changer le tick de son retrait :
    /// `removal` et `output` sont incertains. `nominal` et [`HrdTimes::nominal_output`] restent justes.
    pub vague: bool,
    /// Cette image initialise le HRD : l'origine des temps change.
    pub restarted: bool,
}

impl HrdTimes {
    /// Sortie si le retrait est nominal : celle que désigne le PTS (H.222.0 §2.4.3.7).
    #[must_use]
    pub fn nominal_output(&self) -> Option<i128> {
        self.output.map(|o| o - self.removal + self.nominal)
    }
}

/// Simulation d'un test : l'état est constant, hormis les images qui attendent leur retrait.
#[derive(Debug, Clone)]
pub struct Cpb {
    p: CpbParams,
    u: Scale,
    s: State,
}

/// Unités de temps, exactes.
#[derive(Debug, Clone, Copy)]
struct Scale {
    /// Unités par seconde.
    second: i128,
    /// 1/90 000 s, un bit au débit déclaré, un tick d'horloge.
    khz90: i128,
    bit: i128,
    tick: i128,
    size: i128,
    /// Plus grand instant ou plus grande durée admis : 34 ans.
    most: i128,
}

/// Plus long écart avec l'image précédente qu'on croit après un bouclage du compteur, en secondes. Au-delà,
/// le délai n'a pas bouclé : il a cessé d'avancer, ou l'encodeur est reparti de 0 (fichiers mis bout à
/// bout).
const LONGEST_WRAP: i128 = 1;

const VERSION: u32 = u32::from_le_bytes(*b"cpb2");

#[derive(Debug, Clone)]
struct State {
    /// `None` : le HRD attend une mise en buffer.
    run: Option<Run>,
    /// Pourquoi il l'attend.
    idle: UnjudgedWhy,
    /// Instant de la première image qui a attendu la première mise en buffer.
    since: Option<i64>,
    /// Images pas encore retirées, dans l'ordre de décodage.
    queue: VecDeque<Pending>,
    /// Combien, au début de la file, sont entières dans le CPB au dernier instant compté, et leur durée.
    whole: u64,
    held: i128,
    /// Somme des incertitudes de taille, en durée.
    doubt: i128,
}
wire!(State {
    run,
    idle,
    since,
    queue,
    whole,
    held,
    doubt
});

/// HRD initialisé.
#[derive(Debug, Clone, Copy)]
struct Run {
    /// Retrait nominal de la 1re image de la période, et son avance d'arrivée sur les suivantes :
    /// délai et décalage initiaux.
    anchor: i128,
    lead: i128,
    /// `CpbDelayOffset`, en ticks.
    offset: i128,
    /// Dernière image de référence des délais : retrait nominal, délai codé, partie haute.
    kept: i128,
    /// 0 après une mise en buffer : tout délai non nul la suit.
    coded: i128,
    msb: i128,
    /// Dernière image : retrait nominal, et fin d'arrivée.
    nominal: i128,
    end: i128,
    /// [`State::doubt`] au dernier départ des arrivées.
    sure: i128,
}
wire!(Run {
    anchor,
    lead,
    offset,
    kept,
    coded,
    msb,
    nominal,
    end,
    sure
});

#[derive(Debug, Clone, Copy)]
struct Pending {
    decode_idx: u32,
    start: i128,
    end: i128,
    removal: i128,
    /// [`State::doubt`] au départ des arrivées qui précède.
    sure: i128,
    /// Faible délai : l'incertitude des tailles peut changer le tick du retrait.
    vague: bool,
    /// Il est déjà dit que sa taille manque pour la juger.
    told: bool,
}
wire!(Pending {
    decode_idx,
    start,
    end,
    removal,
    sure,
    vague,
    told
});

/// tg de C-15 et C-16 : du dernier bit précédent au retrait nominal.
#[derive(Clone, Copy)]
enum Gap {
    /// Première image du HRD : il n'y en a pas.
    First,
    /// Il dépend de tailles inconnues.
    Unsure,
    Exact(i128),
}

/// Image à placer.
#[derive(Clone, Copy)]
struct Placed {
    run: Run,
    start: i128,
    /// Ticks à retrancher de sa sortie (`DpbDelayOffset`).
    output_offset: i128,
    gap: Gap,
    /// Cette image initialise le HRD.
    fresh: bool,
}

fn ceil(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}

fn clamp(v: i128) -> i64 {
    i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
}

fn lcm(a: i128, b: i128) -> Option<i128> {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (a / x).checked_mul(b)
}

impl Scale {
    fn new(p: &CpbParams) -> Result<Scale, NoModel> {
        if p.rate.bit_rate == 0 || p.rate.cpb_size == 0 {
            return Err(NoModel::NothingDeclared);
        }
        let tick = p.tick.filter(|t| t.num > 0 && t.den > 0);
        let tick = tick.ok_or(NoModel::NoClock)?;
        let (rate, num, den) = (p.rate.bit_rate.into(), tick.num.into(), tick.den.into());
        let second = lcm(90_000, rate)
            .and_then(|v| lcm(v, den))
            .filter(|&v| v <= 1 << 80)
            .ok_or(NoModel::Extreme)?;
        let most = second << 30;
        let bit = second / rate;
        // Un tick de plus de 12 jours, ou un CPB de plus de 34 ans.
        let of = |a: i128, b: i128, most| a.checked_mul(b).filter(|&v| v <= most);
        let tick = of(second / den, num, second << 20).ok_or(NoModel::Extreme)?;
        let size = of(bit, p.rate.cpb_size.into(), most).ok_or(NoModel::Extreme)?;
        Ok(Scale {
            second,
            khz90: second / 90_000,
            bit,
            tick,
            size,
            most,
        })
    }

    /// En [`HRD_UNITS`] par tick de 27 MHz, vers le bas. Les secondes entières à part : le produit
    /// tient.
    fn public(&self, t: i128) -> i128 {
        let per_second = i128::from(TICKS_PER_SECOND) * HRD_UNITS;
        t.div_euclid(self.second) * per_second
            + (t.rem_euclid(self.second) * per_second).div_euclid(self.second)
    }

    fn ticks(&self, t: i128) -> i64 {
        clamp(self.public(t).div_euclid(HRD_UNITS))
    }

    /// Durée positive, en ticks de 27 MHz, vers le haut.
    fn late(&self, t: i128) -> i64 {
        clamp(-self.public(-t).div_euclid(HRD_UNITS))
    }

    fn bits(&self, bits: u64) -> Option<i128> {
        self.within(i128::from(bits).checked_mul(self.bit)?)
    }

    fn within(&self, t: i128) -> Option<i128> {
        (t.abs() <= self.most).then_some(t)
    }

    fn times(&self, ticks: i128) -> Option<i128> {
        self.within(ticks.checked_mul(self.tick)?)
    }
}

impl Cpb {
    /// `Err` : rien n'est simulé, et pourquoi.
    pub fn new(p: CpbParams) -> Result<Cpb, NoModel> {
        Ok(Cpb {
            u: Scale::new(&p)?,
            p,
            s: State {
                run: None,
                idle: UnjudgedWhy::BeforeBuffering,
                since: None,
                queue: VecDeque::new(),
                whole: 0,
                held: 0,
                doubt: 0,
            },
        })
    }

    /// Image suivante, dans l'ordre de décodage. `None` : elle n'a pas d'instant, et c'est dit.
    pub fn push(&mut self, au: &HrdAu<'_>, out: &mut dyn Sink) -> Option<HrdTimes> {
        let period = au.buffering.map(|b| (b, self.initial(b)));
        if let Some((_, None)) = period {
            // Cette mise en buffer ne dit rien de ce test.
            self.skip(UnjudgedWhy::NoSchedule, au.decode_idx, out);
            return None;
        }
        let period = period.and_then(|(b, first)| Some((b, first?)));
        let idle = self.s.run.is_none();
        if self.s.queue.len() >= MAX_WAITING {
            self.skip(UnjudgedWhy::Backlog, au.decode_idx, out);
        }
        if let Some(run) = self.s.run {
            match self.next(run, au, period) {
                Ok(placed) => return self.place(au, period, placed, out),
                Err(why) => self.skip(why, au.decode_idx, out),
            }
        } else if idle && period.is_none() {
            self.wait(au.time);
            out.unjudged(self.s.idle, au.decode_idx, 0);
        }
        // Toute mise en buffer peut initialiser le HRD (§C.1).
        let placed = self.start(au, period?);
        self.place(au, period, placed, out)
    }

    /// Attente de la première mise en buffer : un bord de capture tant qu'elle est courte.
    fn wait(&mut self, time: Option<i64>) {
        if self.s.idle != UnjudgedWhy::BeforeBuffering {
            return;
        }
        let short = time.is_some_and(|t| {
            let since = *self.s.since.get_or_insert(t);
            t.abs_diff(since) <= MAX_START_WAIT.unsigned_abs()
        });
        if !short {
            self.s.idle = UnjudgedWhy::BufferingLate;
        }
    }

    /// Image `decode_idx` perdue, abîmée ou sans jeu de paramètres : plus rien n'est jugé, jusqu'à la
    /// mise en buffer suivante.
    pub fn skip(&mut self, why: UnjudgedWhy, decode_idx: u32, out: &mut dyn Sink) {
        let t = self.s.run.map_or(0, |r| self.u.ticks(r.nominal));
        self.stop(out);
        self.s.idle = why;
        out.unjudged(why, decode_idx, t);
    }

    /// Images entrées qui attendent leur retrait. Une seule ne garde que [`MAX_WAITING`] images ; à l'appelant
    /// de borner la somme de plusieurs tests.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.s.queue.len()
    }

    /// Fin du flux : juge les retraits qui restent.
    pub fn finish(mut self, out: &mut dyn Sink) {
        self.settle(None, true, out);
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
    pub fn restore(b: &[u8]) -> Option<Cpb> {
        let mut from = open(VERSION, b)?;
        let p = CpbParams::get(&mut from)?;
        let s = State::get(&mut from)?;
        let u = Scale::new(&p).ok()?;
        from.is_empty().then_some(Cpb { p, u, s })
    }

    /// Délais initiaux de ce test.
    fn initial(&self, b: &BufferingPeriod) -> Option<InitialDelay> {
        let list = if self.p.test.nal { &b.nal } else { &b.vcl };
        list.get(usize::from(self.p.test.index)).copied()
    }

    /// Délais alternatifs écrits pour ce test.
    fn written_alternative(&self, b: &BufferingPeriod) -> Option<InitialDelay> {
        let list = if self.p.test.nal {
            &b.nal_alt
        } else {
            &b.vcl_alt
        };
        list.get(usize::from(self.p.test.index)).copied()
    }

    /// Ceux qui s'appliquent : pour une image BLA sans images RASL.
    fn alternative(&self, au: &HrdAu<'_>, b: &BufferingPeriod) -> Option<InitialDelay> {
        self.written_alternative(b).filter(|_| au.bla_without_rasl)
    }

    /// Image qui initialise le HRD : premier bit à 0 (C-2, C-7 ; HEVC : C-9).
    fn start(&self, au: &HrdAu<'_>, (b, first): (&BufferingPeriod, InitialDelay)) -> Placed {
        let alternative = self.alternative(au, b);
        let first = alternative.unwrap_or(first);
        let offsets = alternative.map_or((0, 0), |_| (b.cpb_delay_offset, b.dpb_delay_offset));
        let nominal = i128::from(first.delay) * self.u.khz90;
        Placed {
            run: Run {
                anchor: nominal,
                lead: nominal + i128::from(first.offset) * self.u.khz90,
                offset: offsets.0.into(),
                kept: nominal,
                coded: 0,
                msb: 0,
                nominal,
                end: 0,
                sure: 0,
            },
            start: 0,
            output_offset: offsets.1.into(),
            gap: Gap::First,
            fresh: true,
        }
    }

    /// Image suivante d'un HRD initialisé.
    fn next(
        &mut self,
        mut run: Run,
        au: &HrdAu<'_>,
        period: Option<(&BufferingPeriod, InitialDelay)>,
    ) -> Result<Placed, UnjudgedWhy> {
        let u = self.u;
        let splice = period.filter(|(b, _)| b.concatenation);
        let last = (run.nominal, run.end);
        let sum = |a: i128, b: Option<i128>| u.within(a + b?);
        let nominal = if let Some((b, first)) = splice {
            // C-10, délai au plus court après la dernière référence, ou assez long pour le remplissage.
            let delta = b.cpb_removal_delay_delta.ok_or(UnjudgedWhy::NoSchedule)?;
            let fill = i128::from(first.delay) * u.khz90 + last.1 - last.0;
            let ticks = ceil(fill, u.tick);
            if ceil(fill + self.s.doubt - run.sure, u.tick)
                != ceil(fill - self.s.doubt + run.sure, u.tick)
            {
                // Tailles incertaines, et le tick en dépend : le HRD repart de cette image, avec
                // l'arrondi de son délai.
                let mut placed = self.start(au, (b, first));
                placed.run.sure = -u.khz90;
                placed.gap = Gap::Unsure;
                return Ok(placed);
            }
            let after = sum(run.kept, u.times(delta.into()));
            let filled = sum(last.0, u.times(ticks));
            after.zip(filled).map(|(a, b)| a.max(b))
        } else {
            let coded = i128::from(au.removal_delay.ok_or(UnjudgedWhy::NoSchedule)?);
            let wraps = coded <= run.coded;
            // D-1, D-2.
            let msb = run.msb + (i128::from(wraps) << self.p.delay_bits.min(32));
            let nominal = sum(run.anchor, u.times(msb + coded - run.offset));
            if wraps && nominal.is_some_and(|t| t - last.0 > LONGEST_WRAP * u.second) {
                return Err(UnjudgedWhy::HrdDelay);
            }
            if !au.discardable {
                (run.coded, run.msb) = (coded, msb);
            }
            nominal
        };
        let nominal = nominal
            .filter(|&t| t > last.0)
            .ok_or(UnjudgedWhy::HrdDelay)?;
        run.nominal = nominal;
        if !au.discardable {
            run.kept = nominal;
        }
        let mut lead = run.lead;
        let mut output_offset = 0;
        if let Some((b, first)) = period {
            lead = i128::from(first.delay) * u.khz90;
            let offsets = self
                .alternative(au, b)
                .map_or((0, 0), |_| (b.cpb_delay_offset, b.dpb_delay_offset));
            run = Run {
                anchor: nominal,
                lead: lead + i128::from(first.offset) * u.khz90,
                offset: offsets.0.into(),
                kept: nominal,
                coded: 0,
                msb: 0,
                ..run
            };
            output_offset = offsets.1.into();
        }
        let earliest = nominal - lead;
        let mut start = if self.p.rate.cbr {
            last.1
        } else {
            last.1.max(earliest)
        };
        let mut gap = Gap::Exact(nominal - last.1);
        if period.is_some() && self.s.doubt > run.sure {
            // Tailles incertaines : le HRD repart de cette image, à la même heure. Les précédentes en
            // voient trop de bits si elle entre plus tôt : leur doute augmente d'autant. Le sien compte
            // l'arrondi du délai, une période de 90 kHz.
            let sooner = (start - earliest).max(0);
            let doubt = self.s.doubt.checked_add(sooner);
            self.s.doubt = doubt.ok_or(UnjudgedWhy::HrdDelay)?;
            run.sure = self.s.doubt - u.khz90;
            start = earliest;
            gap = Gap::Unsure;
        }
        Ok(Placed {
            run,
            start,
            output_offset,
            gap,
            fresh: false,
        })
    }

    /// Instants de l'image, ses fautes, et son attente.
    fn place(
        &mut self,
        au: &HrdAu<'_>,
        period: Option<(&BufferingPeriod, InitialDelay)>,
        placed: Placed,
        out: &mut dyn Sink,
    ) -> Option<HrdTimes> {
        let u = self.u;
        let Placed {
            mut run,
            start,
            output_offset,
            gap,
            fresh,
        } = placed;
        if fresh {
            self.stop(out);
        }
        let (bits, slack) = if self.p.test.nal {
            (au.nal_bits, au.nal_slack)
        } else {
            (au.vcl_bits, 0)
        };
        let sized = u.bits(bits).zip(u.bits(slack)).and_then(|(bits, slack)| {
            let end = u.within(start + bits)?;
            Some((end, self.s.doubt.checked_add(slack)?))
        });
        let output = au
            .output_delay
            .map(|d| u.times(i128::from(d) - output_offset));
        let (Some((end, doubt)), false) = (sized, output == Some(None)) else {
            self.skip(UnjudgedWhy::HrdDelay, au.decode_idx, out);
            return None;
        };
        self.settle(Some(start), true, out);
        run.end = end;
        self.s.doubt = doubt;
        let doubt = doubt - run.sure;
        let nominal = run.nominal;
        let late = end - nominal;
        let removal = if self.p.low_delay && late > 0 {
            // C-11 ; HEVC : C-13.
            nominal + ceil(late, u.tick) * u.tick
        } else {
            nominal
        };
        let at = u.ticks(nominal);
        // Au pire, l'image est-elle encore en retard, ou finit-elle à l'heure ?
        let straddles = doubt > 0 && late <= doubt && late + doubt > 0;
        let vague = self.p.low_delay && doubt > 0 && late + doubt > 0;
        if !self.p.low_delay && late > doubt {
            out.fault(&messages::CPB_UNDERFLOW, au.decode_idx, at, u.late(late));
        }
        if let Some((b, first)) = period {
            self.initial_delay(au.decode_idx, at, (b, first), gap, out);
        }
        let told = matches!(gap, Gap::Unsure) || (!self.p.low_delay && straddles);
        if told {
            out.unjudged(UnjudgedWhy::UnknownSize, au.decode_idx, at);
        }
        self.s.queue.push_back(Pending {
            decode_idx: au.decode_idx,
            start,
            end,
            removal,
            sure: run.sure,
            vague,
            told,
        });
        self.s.run = Some(run);
        Some(HrdTimes {
            arrival: (u.public(start), u.public(end)),
            nominal: u.public(nominal),
            removal: u.public(removal),
            output: output.flatten().map(|d| u.public(removal + d)),
            vague,
            restarted: fresh,
        })
    }

    /// Bornes du délai initial : sa sémantique, qui vaut aussi pour le délai alternatif, puis C-15 et C-16 (HEVC : C-18 et C-19).
    fn initial_delay(
        &self,
        idx: u32,
        at: i64,
        (b, first): (&BufferingPeriod, InitialDelay),
        gap: Gap,
        out: &mut dyn Sink,
    ) {
        let u = &self.u;
        let wrong = |d: &InitialDelay| d.delay == 0 || i128::from(d.delay) * u.khz90 > u.size;
        for (rule, d) in [
            (&messages::CPB_INITIAL_RANGE, Some(first)),
            (&messages::CPB_ALT_RANGE, self.written_alternative(b)),
        ] {
            if let Some(d) = d.filter(wrong) {
                out.fault(rule, idx, at, d.delay.into());
            }
        }
        let Gap::Exact(gap) = gap else { return };
        let delay = i128::from(first.delay);
        let (low, high) = (gap.div_euclid(u.khz90), ceil(gap, u.khz90));
        let off = if delay > high {
            delay - high
        } else if self.p.rate.cbr && delay < low {
            delay - low
        } else {
            return;
        };
        out.fault(&messages::CPB_INITIAL_DELAY, idx, at, clamp(off));
    }

    /// Retraits jusqu'à `until` compris : tout ce qui est entré jusque-là est connu. `exact` = faux : la
    /// suite manque, et le contenu est un minimum. Un débordement reste sûr, mais la courbe s'arrête.
    fn settle(&mut self, until: Option<i128>, exact: bool, out: &mut dyn Sink) {
        while let Some(&n) = self.s.queue.front() {
            let t = n.removal;
            if until.is_some_and(|u| t > u) {
                return;
            }
            let mut partial = 0;
            while let Some(a) = usize::try_from(self.s.whole)
                .ok()
                .and_then(|i| self.s.queue.get(i))
            {
                if a.end > t {
                    partial = (t - a.start).max(0);
                    break;
                }
                self.s.held += a.end - a.start;
                self.s.whole += 1;
            }
            let before = self.s.held + partial;
            let after = if self.s.whole > 0 {
                self.s.whole -= 1;
                self.s.held -= n.end - n.start;
                self.s.held + partial
            } else {
                // Incomplète à son retrait : c'est elle qui entre encore.
                0
            };
            self.s.queue.pop_front();
            let at = self.u.ticks(t);
            let bytes = |v| u64::try_from(ceil(v, 8 * self.u.bit)).unwrap_or(u64::MAX);
            let held = (exact && !n.vague).then(|| bytes(before));
            out.held(Buf::Cpb, n.decode_idx, held);
            if exact {
                out.level(Buf::Cpb, at, bytes(before));
                out.level(Buf::Cpb, at, bytes(after));
            }
            let doubt = self.s.doubt - n.sure;
            // Un retrait incertain peut tomber quelques ticks plus tard, et le CPB se remplit encore.
            let later = if n.vague {
                ceil(doubt, self.u.tick) * self.u.tick
            } else {
                0
            };
            if before - doubt > self.u.size && !n.vague {
                let bits = clamp(ceil(before, self.u.bit));
                out.fault(&messages::CPB_OVERFLOW, n.decode_idx, at, bits);
            } else if doubt > 0 && before + doubt + later > self.u.size && !n.told {
                out.unjudged(UnjudgedWhy::UnknownSize, n.decode_idx, at);
            }
        }
    }

    /// Le HRD s'arrête : ce qui est entré est compté, puis tout est oublié.
    fn stop(&mut self, out: &mut dyn Sink) {
        if let Some(run) = self.s.run {
            self.settle(Some(run.end), true, out);
            self.settle(None, false, out);
        }
        self.s.run = None;
        (self.s.whole, self.s.held, self.s.doubt) = (0, 0, 0);
    }
}
