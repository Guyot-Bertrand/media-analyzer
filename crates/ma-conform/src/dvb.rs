//! Diffusion DVB (sous-famille `dvb`), ETSI TS 101 154, dans un TS seulement (l'intervalle entre points
//! d'accès, lui, est mesuré partout) : points d'accès et SEI
//! du HLG ici, formats et couleur dans [`crate::dvb_formats`].
//!
//! **Point d'accès** (§3.1) : IDR ou image I à reprise immédiate en H.264, IRAP ou `TRAIL_R`
//! entièrement I à reprise exacte en HEVC, précédées de tous leurs jeux de paramètres ; en-tête de
//! séquence suivi d'une image I en MPEG-2. Une autre image I qui a ses jeux en est **peut-être** un :
//! elle clôt l'intervalle en cours, sans qu'aucune faute ne lui soit reprochée.
//!
//! **Intervalles** : en temps de décodage. La mesure s'arrête et repart à une perte, à une entrée
//! illisible et à un saut des horodatages, où un point d'accès a pu disparaître. Un saut annoncé,
//! ou un pas bien plus long que le précédent ([`Pace`]) : la limite de 10 s de l'ordre de sortie est
//! plus haute que les intervalles jugés ici.

use ma_core::facts::{FactId, FactSource, VideoFacts};
use ma_core::{Codec, RapKind};

use crate::log::{Detail, Measured, Sink, text, uint};
use crate::output::{Entry, Start, TimeBase, elapsed};
use crate::{AuInput, ConfRule, Declared, TrackContext, Why, Wrapping, dvb_formats, rule};

/// Édition vérifiée (mai 2026), citée par chaque constat.
pub(crate) const EDITION: &str = "V2.10.1";

/// Bornes en millisecondes.
const INTERVAL_MS: u64 = 5_000;
const MEAN_MS: u64 = 2_000;
const MPEG2_MS: u64 = 500;

/// Dépassement de `limit` par `ticks` / `n` (90 kHz) : une cadence en 1000/1001 allonge d'autant une
/// durée comptée en images.
fn exceeds(ticks: u64, n: u64, limit: u64) -> bool {
    ticks.saturating_mul(1_000) > limit * 90 * 1_001 * n
}

#[derive(Clone, Copy)]
struct At {
    sequence: u32,
    idx: u32,
    time: i64,
}

/// Début de l'intervalle en cours.
#[derive(Clone, Copy)]
struct Anchor {
    at: At,
    /// Un point d'accès ; faux : le début de la mesure.
    point: bool,
}

/// Pas des temps de décodage d'une entrée à la suivante, en 90 kHz.
#[derive(Default)]
struct Pace {
    last: Option<i64>,
    /// Entrées lues depuis `last`, celle-ci comprise.
    entries: i64,
    step: Option<i64>,
}

impl Pace {
    /// Pas d'une image le plus long : DVB admet 23,976 images par seconde ou plus.
    const LONGEST: i64 = 90_000;
    /// Un pas plus long que tant de fois le précédent est un saut.
    const FACTOR: i64 = 4;

    /// L'entrée est-elle séparée de la précédente par plus qu'une durée d'image ? Une image sans
    /// temps (PES de plusieurs images) compte dans le pas suivant.
    fn breaks(&mut self, time: Option<i64>) -> bool {
        self.entries += 1;
        let Some(time) = time else { return false };
        let entries = std::mem::take(&mut self.entries);
        let Some(last) = self.last.replace(time) else {
            return false;
        };
        let step = elapsed(last, time) / entries;
        let limit = self.step.map_or(Pace::LONGEST, |s| {
            s.saturating_mul(Pace::FACTOR).clamp(1, Pace::LONGEST)
        });
        let breaks = step > limit;
        self.step = (!breaks && step > 0).then_some(step);
        breaks
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Point {
    No,
    Maybe,
    Sure,
}

#[allow(clippy::struct_excessive_bools)] // faits indépendants
pub(crate) struct Dvb {
    codec: Codec,
    /// Dans un TS, un point d'accès se juge sur les octets de l'image ; ailleurs, ses jeux de paramètres
    /// peuvent être hors du flux, et l'index le dit.
    ts: bool,
    /// Les règles DVB sont jugées ; faux : seule la mesure des intervalles sert.
    judged: bool,
    /// Intervalles de chaque séquence, par rang croissant.
    spans: Vec<Spans>,
    /// Ceux de la séquence en cours.
    pub descriptors: Declared,
    time: TimeBase,
    pace: Pace,
    anchor: Option<Anchor>,
    last: Option<At>,
    /// Intervalles entre deux points d'accès : 1er début, somme et nombre.
    first: Option<At>,
    sum: u64,
    count: u64,
    /// Un intervalle entier a été mesuré, ou une faute levée.
    measured: bool,
    /// Un point d'accès sans temps.
    undated: bool,
    /// Séquences lues.
    sequences: Vec<u32>,
    /// De la séquence en cours : entrées, points sûrs, indicateurs connus, jeux vérifiables.
    read: bool,
    points: bool,
    indicated: bool,
    announced: bool,
    /// Transfert déclaré par la séquence en cours.
    transfer: Option<FactTransfer>,
    /// Dernière valeur de la SEI `alternative_transfer_characteristics` à un point d'accès.
    alternative: Option<u8>,
    /// Une coupure a pu emporter la dernière de ces SEI, exigée une seule fois à un passage au SDR
    /// (§5.14.4.4.2.2.2) : la PMT ne suffit plus à dire que le flux est en HLG.
    sei_lost: bool,
    /// Dans la séquence : un point d'accès en transfert 14 que rien ne dit HLG ou SDR.
    ambiguous: bool,
    /// Des images sont d'un flux SVC ou MVC : aucun point d'accès n'y est cherché.
    layered: bool,
    /// Clause de l'intervalle MPEG-2.
    mpeg2_clause: &'static str,
}

/// Intervalles entre points d'accès d'une séquence (celle où ils finissent), en 90 kHz.
#[derive(Default)]
struct Spans {
    sequence: u32,
    /// Entre deux points d'accès.
    longest: u64,
    sum: u64,
    count: u64,
    /// Le plus long de ceux qui commencent ou finissent avec la mesure : une borne inférieure.
    open: u64,
}

impl Spans {
    fn measured(&self, limit: u64) -> Option<Measured> {
        // Seul, un intervalle coupé ne dit que ce qu'il dépasse.
        let known = self.count > 0 || exceeds(self.open, 1, limit);
        known.then(|| Measured {
            sequence: self.sequence,
            max_bps: None,
            rap_max: Some(self.longest.max(self.open)),
            rap_mean: self.sum.checked_div(self.count),
        })
    }
}

type FactTransfer = (u8, Option<FactSource>);

impl Dvb {
    pub fn new(ctx: &TrackContext<'_>, judged: bool) -> Dvb {
        Dvb {
            codec: ctx.codec,
            ts: ctx.wrapping == Wrapping::Ts,
            judged,
            spans: Vec::new(),
            descriptors: Declared::of(ctx),
            time: TimeBase::default(),
            pace: Pace::default(),
            anchor: None,
            last: None,
            first: None,
            sum: 0,
            count: 0,
            measured: false,
            undated: false,
            sequences: Vec::new(),
            read: false,
            points: false,
            indicated: false,
            announced: false,
            transfer: None,
            alternative: None,
            sei_lost: false,
            ambiguous: false,
            layered: false,
            mpeg2_clause: "ETSI TS 101 154 §5.1.7",
        }
    }

    pub fn open(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        self.transfer = f.transfer.map(|t| (t, f.source(FactId::Transfer)));
        if self.transfer.is_none_or(|(t, _)| t != 14) {
            // Un autre signal : ce que la SEI disait ne vaut plus pour la suite.
            self.alternative = None;
            self.sei_lost = false;
        }
        if self.codec == Codec::Mpeg2 {
            self.mpeg2_clause = dvb_formats::mpeg2_rap_clause(f);
        }
        if self.judged {
            dvb_formats::judge(f, &self.descriptors, sink);
        }
    }

    /// `access` : MPEG-2, l'entrée porte un en-tête de séquence puis une image I.
    pub fn entry(&mut self, au: &AuInput<'_>, e: &Entry, access: bool, sink: &mut Sink<'_>) {
        let sequence = sink.log.sequence();
        self.read = true;
        self.layered |= e.layered;
        if self.sequences.last() != Some(&sequence) {
            self.sequences.push(sequence);
        }
        let time = au.dts.or(au.pts);
        let jump = self.pace.breaks(time) | self.time.jumps(au);
        // Début d'image non lu, mais des jeux de paramètres reçus : peut-être un point d'accès. Sans
        // jeux dans l'entrée, ce n'en est pas un.
        let hidden = (e.broken || (e.units > 0 && e.start.is_none())) && e.sets != [false; 2];
        if sink.quiet || jump || hidden {
            self.stop(sink);
            // Sans SEI lue avant elle, la coupure n'en a emporté aucune que le flux aurait montrée.
            self.sei_lost |= self.alternative.is_some();
            self.alternative = None;
        }
        if sink.quiet || hidden {
            return;
        }
        let point = match (self.codec, e.start) {
            _ if !self.ts => match au.rap {
                RapKind::None => Point::No,
                _ => Point::Sure,
            },
            (Codec::Mpeg2, _) if access => Point::Sure,
            (Codec::H264 | Codec::Hevc, Some(s)) => self.classify(au, s, sink),
            _ => Point::No,
        };
        if point == Point::Sure {
            self.sure(au, e.start, sink);
        }
        // Sans DTS dans le PES, le temps de décodage est le PTS (H.222.0 §2.4.3.7).
        let Some(time) = time else {
            if point != Point::No {
                self.undated = true;
                self.anchor = None;
                self.last = None;
            }
            return;
        };
        let at = At {
            sequence,
            idx: au.decode_idx,
            time,
        };
        if point != Point::No {
            self.reach(at, sink);
        }
        let point = point != Point::No;
        if point || self.anchor.is_none() {
            self.anchor = Some(Anchor { at, point });
        }
        self.last = Some(at);
    }

    fn classify(&mut self, au: &AuInput<'_>, s: Start, sink: &mut Sink<'_>) -> Point {
        let immediate = matches!(
            au.rap,
            RapKind::Recovery {
                pres_span: 0,
                exact: true,
                ..
            }
        );
        let candidate = if self.codec == Codec::H264 {
            s.nal == 5 || (s.intra && immediate)
        } else {
            matches!(s.nal, 16..=21) || (s.nal == 1 && s.intra && immediate)
        };
        let sets = [(s.vps, "VPS"), (s.sps, "SPS"), (s.pps, "PPS")];
        let missing = sets.iter().find(|(present, _)| !present);
        match missing {
            None if candidate => Point::Sure,
            None if s.intra => Point::Maybe,
            Some((_, name)) if candidate => {
                self.announced |= au.random_access.is_some();
                if au.random_access == Some(true) {
                    let clause = if self.codec == Codec::H264 {
                        "ETSI TS 101 154 §3.1"
                    } else {
                        "ETSI TS 101 154 §5.14.1.8.0"
                    };
                    sink.picture(&rule::DVB_RAP_PARAMS, name, || Detail {
                        fact: Some(FactId::RandomAccess),
                        ..Detail::new(vec![text(*name), text(EDITION), text(clause)])
                    });
                }
                Point::No
            }
            _ => Point::No,
        }
    }

    /// Règles d'un point d'accès sûr.
    fn sure(&mut self, au: &AuInput<'_>, start: Option<Start>, sink: &mut Sink<'_>) {
        self.points = true;
        self.announced = true;
        self.indicated |= au.random_access.is_some();
        if au.random_access == Some(false) {
            let codec = if self.codec == Codec::Mpeg2 {
                "mpeg2"
            } else {
                "other"
            };
            sink.picture(&rule::DVB_RAP_INDICATOR, "", || Detail {
                fact: Some(FactId::RandomAccess),
                ..Detail::new(vec![
                    text(codec),
                    text(EDITION),
                    text("ETSI TS 101 154 §4.1.5.1"),
                ])
            });
        }
        if self.codec != Codec::Hevc {
            return;
        }
        // Le transfert 14 sans SEI est aussi celui du SDR BT.2020 : il faut un signe du HLG.
        let hdr = self
            .descriptors
            .get()
            .hevc
            .is_some_and(|d| d.hdr_wcg_idc == 2);
        if let Some(v) = start.and_then(|s| s.alternative) {
            self.alternative = Some(v);
            self.sei_lost = false;
        } else if let Some((14, field)) = self.transfer {
            match self.alternative {
                Some(18) => {}
                None if hdr && !self.sei_lost => {}
                // Annoncé SDR par la dernière SEI.
                Some(_) => return,
                None => {
                    self.ambiguous = true;
                    return;
                }
            }
            sink.picture(&rule::DVB_HLG_SEI, "", || Detail {
                fact: Some(FactId::Transfer),
                field,
                values: vec![text(EDITION), text("ETSI TS 101 154 §5.14.4.4.2.1")],
            });
        }
    }

    /// Point d'accès daté : clôt l'intervalle en cours.
    fn reach(&mut self, at: At, sink: &mut Sink<'_>) {
        let Some(from) = self.anchor else { return };
        let Ok(ticks) = u64::try_from(elapsed(from.at.time, at.time)) else {
            return;
        };
        if from.point {
            self.first.get_or_insert(from.at);
            self.sum = self.sum.saturating_add(ticks);
            self.count += 1;
            self.measured = true;
        }
        let spans = self.spans(at.sequence);
        if from.point {
            spans.longest = spans.longest.max(ticks);
            spans.sum = spans.sum.saturating_add(ticks);
            spans.count += 1;
        } else {
            spans.open = spans.open.max(ticks);
        }
        let reason = if from.point { "between" } else { "start" };
        self.interval(reason, ticks, from.at, at, sink);
    }

    /// Fin de la mesure : fin du flux, perte ou saut.
    fn stop(&mut self, sink: &mut Sink<'_>) {
        let (Some(from), Some(last)) = (self.anchor.take(), self.last.take()) else {
            return;
        };
        if let Ok(ticks) = u64::try_from(elapsed(from.at.time, last.time)) {
            let spans = self.spans(last.sequence);
            spans.open = spans.open.max(ticks);
            let reason = if from.point { "end" } else { "none" };
            self.interval(reason, ticks, from.at, last, sink);
        }
    }

    /// Intervalles de la séquence `sequence`, la dernière ou celle d'avant.
    fn spans(&mut self, sequence: u32) -> &mut Spans {
        let known = self.spans.iter().rposition(|s| s.sequence == sequence);
        let at = known.unwrap_or_else(|| {
            self.spans.push(Spans {
                sequence,
                ..Spans::default()
            });
            self.spans.len() - 1
        });
        &mut self.spans[at]
    }

    fn interval(
        &mut self,
        reason: &'static str,
        ticks: u64,
        from: At,
        to: At,
        sink: &mut Sink<'_>,
    ) {
        let (rule, limit, clause) = self.interval_rule();
        if !exceeds(ticks, 1, limit) {
            return;
        }
        self.measured = true;
        sink.raise((to.sequence, to.idx), rule, reason, true, || Detail {
            fact: Some(FactId::RapInterval),
            ..Detail::new(vec![
                text(reason),
                uint(ticks / 90),
                uint(limit),
                uint(from.idx),
                text(EDITION),
                text(clause),
            ])
        });
    }

    fn interval_rule(&self) -> (&'static ConfRule, u64, &'static str) {
        match self.codec {
            Codec::Mpeg2 => (&rule::DVB_MPEG2_RAP, MPEG2_MS, self.mpeg2_clause),
            Codec::H264 => (
                &rule::DVB_RAP_INTERVAL,
                INTERVAL_MS,
                "ETSI TS 101 154 §5.5.5.1",
            ),
            Codec::Hevc => (
                &rule::DVB_RAP_INTERVAL,
                INTERVAL_MS,
                "ETSI TS 101 154 §5.14.1.8.1",
            ),
        }
    }

    /// Fin de la séquence.
    pub fn close(&mut self, sink: &mut Sink<'_>) {
        if std::mem::take(&mut self.read) {
            let sequence = sink.log.sequence();
            let why = match (self.points, self.indicated) {
                (false, _) if self.layered => Some(Why::Boundaries),
                (false, _) => Some(Why::NoAccessPoint),
                (true, false) => Some(Why::NoIndicator),
                _ => None,
            };
            if let Some(why) = why {
                sink.log.not_judged(sequence, &rule::DVB_RAP_INDICATOR, why);
            }
            if !self.announced && self.codec != Codec::Mpeg2 {
                let rule = &rule::DVB_RAP_PARAMS;
                let why = if self.layered {
                    Why::Boundaries
                } else {
                    Why::NoAccessPoint
                };
                sink.log.not_judged(sequence, rule, why);
            }
            if self.codec == Codec::Hevc && self.transfer.is_some_and(|(t, _)| t == 14) {
                let why = match (self.points, self.ambiguous) {
                    (false, _) => Some(Why::NoAccessPoint),
                    (true, true) => Some(Why::HlgOrSdr),
                    _ => None,
                };
                if let Some(why) = why {
                    sink.log.not_judged(sequence, &rule::DVB_HLG_SEI, why);
                }
            }
        }
        self.points = false;
        self.ambiguous = false;
        self.indicated = false;
        self.announced = false;
    }

    /// Fin du flux.
    pub fn finish(&mut self, sink: &mut Sink<'_>) {
        self.stop(sink);
        let (rule, limit, clause) = self.interval_rule();
        for s in std::mem::take(&mut self.spans) {
            if let Some(m) = s.measured(limit) {
                sink.log.measure(m);
            }
        }
        let mean = self.codec != Codec::Mpeg2;
        let why = if self.layered {
            Why::Boundaries
        } else if self.undated {
            Why::NoClock
        } else {
            Why::TooShort
        };
        for sequence in std::mem::take(&mut self.sequences) {
            if !self.measured {
                sink.log.not_judged(sequence, rule, why);
            }
            if mean && self.count < 2 {
                sink.log.not_judged(sequence, &rule::DVB_RAP_MEAN, why);
            }
        }
        let Some(first) = self.first.filter(|_| mean && self.count >= 2) else {
            return;
        };
        if exceeds(self.sum, self.count, MEAN_MS) {
            let at = (first.sequence, first.idx);
            sink.raise(at, &rule::DVB_RAP_MEAN, "", false, || Detail {
                fact: Some(FactId::RapInterval),
                ..Detail::new(vec![
                    uint(self.sum / self.count / 90),
                    uint(MEAN_MS),
                    uint(self.count),
                    text(EDITION),
                    text(clause),
                ])
            });
        }
    }
}
