//! Constats : un par séquence, règle et cause, puis un compte d'images.

use ma_core::facts::{FactId, FactSource};
use ma_core::{Codec, Param};

use crate::rule::severity;
use crate::{ConfRule, CountKey, Enabled, Finding, SubFamily, Unjudged, Why};

/// Contenu d'un constat, hors de ce qui l'identifie.
pub(crate) struct Detail {
    pub fact: Option<FactId>,
    pub field: Option<FactSource>,
    /// Dans l'ordre de `MsgDef::params`.
    pub values: Vec<Param>,
}

impl Detail {
    pub fn new(values: Vec<Param>) -> Detail {
        Detail {
            fact: None,
            field: None,
            values,
        }
    }
}

/// Valeurs mesurées dans une séquence ; `None` : pas mesurable, ou dite par une autre entrée.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measured {
    /// Rang de la séquence ([`ma_core::facts::Sequence::index`]).
    pub sequence: u32,
    /// Plus grand débit sur une seconde glissante, en bits par seconde.
    pub max_bps: Option<u64>,
    /// Intervalles entre points d'accès, en 90 kHz : le plus long, et la moyenne de ceux qui vont
    /// d'un point d'accès au suivant.
    pub rap_max: Option<u64>,
    pub rap_mean: Option<u64>,
}

pub(crate) struct Log {
    enabled: Enabled,
    codec: Codec,
    sequence: u32,
    /// 1ers comptes de la séquence précédente (elle peut encore recevoir un constat) et de celle
    /// en cours.
    previous: usize,
    start: usize,
    counts: Vec<(CountKey, u64)>,
    /// Dernière image comptée, par entrée de `counts` ; `None` : faute des paramètres, comptée une
    /// fois.
    last: Vec<Option<u32>>,
    unjudged: Vec<Unjudged>,
    measured: Vec<Measured>,
}

impl Log {
    pub fn new(enabled: Enabled, codec: Codec) -> Log {
        Log {
            enabled,
            codec,
            sequence: 0,
            previous: 0,
            start: 0,
            counts: Vec::new(),
            last: Vec::new(),
            unjudged: Vec::new(),
            measured: Vec::new(),
        }
    }

    pub fn counts(&self) -> &[(CountKey, u64)] {
        &self.counts
    }

    pub fn unjudged(&self) -> &[Unjudged] {
        &self.unjudged
    }

    /// La règle n'a pas pu être jugée dans la séquence `sequence`.
    pub fn not_judged(&mut self, sequence: u32, rule: &'static ConfRule, why: Why) {
        if self.enabled.has(rule.sub) {
            self.unjudged.push(Unjudged {
                rule,
                sequence,
                why,
            });
        }
    }

    pub fn measured(&self) -> &[Measured] {
        &self.measured
    }

    pub fn measure(&mut self, m: Measured) {
        self.measured.push(m);
    }

    /// Oublie les règles non jugées et les valeurs mesurées jusqu'ici.
    pub fn forget(&mut self) {
        self.unjudged.clear();
        self.measured.clear();
    }

    pub fn has(&self, sub: SubFamily) -> bool {
        self.enabled.has(sub)
    }

    pub fn sequence(&self) -> u32 {
        self.sequence
    }

    pub fn open_sequence(&mut self, index: u32) {
        self.sequence = index;
        self.previous = self.start;
        self.start = self.counts.len();
    }
}

/// Où vont les constats d'une entrée d'index.
pub(crate) struct Sink<'a> {
    pub log: &'a mut Log,
    pub out: &'a mut Vec<Finding>,
    pub idx: u32,
    /// Entrée abîmée : rien n'est levé.
    pub quiet: bool,
}

impl Sink<'_> {
    /// Faute de l'image en cours, comptée une fois par image.
    pub fn picture(
        &mut self,
        rule: &'static ConfRule,
        cause: &'static str,
        detail: impl FnOnce() -> Detail,
    ) {
        self.put(rule, cause, true, detail);
    }

    /// `per_picture` faux : faute des paramètres de la séquence, comptée une fois quel que soit le
    /// nombre d'images qui les activent.
    pub fn put(
        &mut self,
        rule: &'static ConfRule,
        cause: &'static str,
        per_picture: bool,
        detail: impl FnOnce() -> Detail,
    ) {
        if !self.quiet {
            self.raise(
                (self.log.sequence, self.idx),
                rule,
                cause,
                per_picture,
                detail,
            );
        }
    }

    /// Lève un constat sur l'image `idx` de la séquence en cours ou de la précédente.
    pub fn raise(
        &mut self,
        (sequence, idx): (u32, u32),
        rule: &'static ConfRule,
        cause: &'static str,
        per_picture: bool,
        detail: impl FnOnce() -> Detail,
    ) {
        let log = &mut *self.log;
        if !log.enabled.has(rule.sub) {
            return;
        }
        let known = log.counts[log.previous..].iter().position(|(k, _)| {
            k.sequence == sequence && k.rule.def.id == rule.def.id && k.cause == cause
        });
        if let Some(i) = known.map(|i| i + log.previous) {
            if per_picture && log.last[i].is_some_and(|l| l != idx) {
                log.last[i] = Some(idx);
                log.counts[i].1 += 1;
            }
            return;
        }
        let key = CountKey {
            rule,
            sequence,
            cause,
            decode_idx: idx,
        };
        log.counts.push((key, 1));
        log.last.push(per_picture.then_some(idx));
        let d = detail();
        debug_assert_eq!(d.values.len(), rule.def.params.len(), "{}", rule.def.id);
        self.out.push(Finding {
            rule,
            fact: d.fact,
            severity: severity(rule, log.codec, cause),
            decode_idx: idx,
            field: d.field,
            params: rule.def.params.iter().copied().zip(d.values).collect(),
        });
    }
}

pub(crate) fn text(s: impl Into<String>) -> Param {
    Param::Text(s.into())
}

pub(crate) fn uint(n: impl Into<u64>) -> Param {
    Param::UInt(n.into())
}
