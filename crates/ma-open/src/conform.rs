//! Conformité vidéo d'une piste pendant le contrôle de syntaxe ([`crate::check`]) : les entrées
//! relues pour la syntaxe passent aussi au [`Checker`], séquence par séquence ; ses constats
//! deviennent des messages (`Family::Video`), et leurs comptes des verdicts en base.
//!
//! **Ne jamais accuser un flux conforme.** Ce que la capture a perdu, ou ce que la passe n'a pas lu,
//! n'est la faute de personne :
//! - une entrée endommagée, ou qui suit une perte, est marquée `discontinuity` ; une jonction
//!   de base de temps, `new_time_base` ;
//! - les faits d'une séquence viennent d'une image intacte. Sans point d'accès intact, l'absence de
//!   métadonnées HDR n'est pas jugée ; si une perte a pu fausser les jeux de paramètres, rien ne l'est ;
//! - les descripteurs de la PMT ne se comparent qu'aux séquences pendant lesquelles ils ne changent
//!   pas ;
//! - une entrée illisible ou de plus de `MAX_AU_BYTES` est sautée et comptée ; au-delà de
//!   `MAX_SEQUENCES`, les images ne se rattachent plus à une séquence connue et ne sont pas jugées.
//!
//! Une règle qui n'a pas pu être jugée est gardée avec sa raison (table `unjudged`) : celles du
//! `Checker` ([`ma_conform::Why`]) et celles de la passe ([`SKIPPED`], [`CUT`], [`TOO_MANY`],
//! [`NO_FACTS`], [`DAMAGED`]).

use ma_conform::{
    AuInput, Checker, ConfRule, Enabled, Finding, MAX_AU_UNITS, Needs, RULES, SubFamily,
    TrackContext, Wrapping, fact_of_syntax_rule, rule,
};
use ma_core::facts::{FactId, HdrNature, MAX_SEQUENCES, Sequence};
use ma_core::{Codec, Family, Message, MessageSink, MsgDef, Param, RapKind, Severity};
use ma_store::{StoreSink, Verdict};

use crate::messages::{PASS_AU_CUT, PASS_AU_SKIPPED, PASS_SEQUENCES_CUT};
use crate::syntax::{SequenceFacts, SyntaxAccess, SyntaxError};

/// Sous-famille des messages de la passe elle-même.
const SUB_FAMILY: &str = "pass";

/// Raisons de la passe : une entrée de la séquence n'a pas été lue ;
const SKIPPED: &str = "au_skipped";
/// n'a pas été examinée en entier ;
const CUT: &str = "au_cut";
/// séquence au-delà de `MAX_SEQUENCES` ;
const TOO_MANY: &str = "sequences_cut";
/// aucune image de la séquence n'est interprétable ;
const NO_FACTS: &str = "no_facts";
/// des octets de la séquence ont été perdus : la règle s'est tue sur les images abîmées, ou n'a pas de
/// faits sûrs à juger.
const DAMAGED: &str = "damaged";

/// Position d'une entrée dans le fichier.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub offset: u64,
    pub packet: Option<u64>,
}

/// Entrée relue, telle que l'index la décrit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Read {
    pub place: Place,
    pub dts: Option<i64>,
    /// `None` : absent du flux.
    pub pts: Option<i64>,
    pub random_access: Option<bool>,
    /// Des octets ont été perdus dans l'entrée ou juste avant elle.
    pub lost: bool,
    /// Une nouvelle base de temps commence à l'entrée.
    pub new_time_base: bool,
}

/// Constat déjà envoyé, dans l'ordre de [`Checker::counts`].
struct Sent {
    fact: Option<FactId>,
    severity: Severity,
    count: u64,
}

/// Entrées sautées d'une piste.
#[derive(Default)]
pub(crate) struct Skipped {
    first: Option<(u32, Place)>,
    count: u64,
}

impl Skipped {
    pub fn add(&mut self, idx: u32, place: Place) {
        self.first.get_or_insert((idx, place));
        self.count += 1;
    }

    /// Le message qui les dit ; `None` : aucune.
    pub fn message(&self, pid: Option<u16>) -> Option<Message> {
        let (idx, place) = self.first?;
        let params = [
            ("count", Param::UInt(self.count)),
            ("first", Param::UInt(idx.into())),
        ];
        Some(info(&PASS_AU_SKIPPED, pid, (idx, place), params))
    }
}

/// Message de la passe elle-même.
fn info<const N: usize>(
    def: &MsgDef,
    pid: Option<u16>,
    at: (u32, Place),
    params: [(&'static str, Param); N],
) -> Message {
    let mut m = Message::new(def, Severity::Info, Family::Video, SUB_FAMILY);
    for (name, value) in params {
        m = m.param(name, value);
    }
    located(m, pid, at)
}

fn located(m: Message, pid: Option<u16>, (idx, place): (u32, Place)) -> Message {
    let mut m = m.at(place.offset).frame(idx);
    if let Some(pid) = pid {
        m = m.pid(pid);
    }
    if let Some(n) = place.packet {
        m = m.packet(n);
    }
    m
}

/// Conformité d'une piste.
pub(crate) struct Conform {
    track: u32,
    /// `None` : ES brut.
    pid: Option<u16>,
    enabled: Enabled,
    access: SyntaxAccess,
    checker: Checker,
    sequences: Vec<Sequence>,
    /// Images à partir d'ici : jamais jugées (trop de séquences).
    end: Option<u32>,
    /// Rang dans `sequences` de la prochaine à ouvrir.
    next: usize,
    /// La séquence en cours n'a pas de faits : ses images ne sont pas jugées.
    unread: bool,
    /// L'entrée précédente n'a pas été jugée.
    resume: bool,
    skipped: Skipped,
    /// Dernière séquence dont une entrée a été dite sautée, coupée, abîmée ([`Self::missed`]).
    said: [Option<u32>; 3],
    /// Position de la 1re entrée coupée, et entrées coupées vues.
    cut: Option<Place>,
    cuts: u64,
    found: Vec<Finding>,
    sent: Vec<Sent>,
    /// 1ers constats de la séquence précédente (leurs comptes peuvent encore croître) et de celle en
    /// cours.
    previous: usize,
    start: usize,
    unjudged: usize,
    done: bool,
}

impl Conform {
    /// Conformité de la piste `track`, lue par `access`. Parcourt ses jeux de paramètres pour
    /// délimiter ses séquences.
    pub fn new(
        access: SyntaxAccess,
        (track, pid): (u32, Option<u16>),
        enabled: Enabled,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Conform, SyntaxError> {
        let mut s = access.sequences(cancel)?;
        // La dernière absorbe toutes les suivantes, qui n'ont pas ses paramètres.
        let end = if s.truncated {
            s.list.pop().map(|s| s.first)
        } else {
            None
        };
        let ts = pid.is_some();
        let ctx = TrackContext {
            codec: access.codec(),
            wrapping: if ts { Wrapping::Ts } else { Wrapping::Raw },
            descriptors: None,
            dovi: None,
        };
        Ok(Conform {
            track,
            pid,
            enabled,
            checker: Checker::new(&ctx, enabled),
            access,
            sequences: s.list,
            end,
            next: 0,
            unread: false,
            resume: false,
            skipped: Skipped::default(),
            said: [None; 3],
            cut: None,
            cuts: 0,
            found: Vec::new(),
            sent: Vec::new(),
            previous: 0,
            start: 0,
            unjudged: 0,
            done: false,
        })
    }

    /// Séquence en cours (0 avant la 1re).
    fn sequence(&self) -> u32 {
        u32::try_from(self.next.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// Règles que la piste peut enfreindre, hors de celles qui ne lisent que les faits si `stream`.
    fn rules(&self, stream: bool) -> impl Iterator<Item = &'static ConfRule> + use<> {
        let (enabled, ts) = (self.enabled, self.pid.is_some());
        let of_ts = |r: &ConfRule| matches!(r.sub, SubFamily::Systems | SubFamily::Dvb);
        RULES.iter().copied().filter(move |r| {
            enabled.has(r.sub) && (ts || !of_ts(r)) && !(stream && r.needs == Needs::Params)
        })
    }

    /// Dit les règles de la séquence `seq` non jugées, pour la raison `why`.
    fn not_judged(&self, seq: u32, stream: bool, why: &'static str, sink: &mut StoreSink) {
        for r in self.rules(stream) {
            sink.unjudged(self.track, seq, r.def.id, why);
        }
    }

    /// Une entrée de la séquence en cours n'a pas été lue, ou pas en entier : dit une fois que les
    /// règles du flux y sont incomplètes.
    fn missed(&mut self, kind: usize, why: &'static str, sink: &mut StoreSink) {
        let seq = self.sequence();
        if self.said[kind].replace(seq) != Some(seq) {
            self.not_judged(seq, true, why, sink);
        }
    }

    /// Ouvre la séquence de l'entrée `idx`, si elle en commence une.
    fn advance(
        &mut self,
        idx: u32,
        descriptors: &dyn Fn(&Sequence) -> Result<Descriptors, SyntaxError>,
        cancel: &dyn Fn() -> bool,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        while let Some(s) = self.sequences.get(self.next).copied()
            && s.first <= idx
        {
            self.next += 1;
            let read = self.access.facts_of(&s, cancel)?;
            self.unread = matches!(read, SequenceFacts::Unread | SequenceFacts::Doubtful(_));
            let (mut f, sure) = match read {
                SequenceFacts::Sure(f) => (f, true),
                SequenceFacts::Partial(f) => (f, false),
                SequenceFacts::Doubtful(_) => {
                    self.not_judged(s.index, false, DAMAGED, sink);
                    continue;
                }
                SequenceFacts::Unread => {
                    self.not_judged(s.index, false, NO_FACTS, sink);
                    continue;
                }
            };
            if self.pid.is_some() {
                let d = descriptors(&s)?;
                self.checker.descriptors(d.as_ref());
                if d.is_none() {
                    f.dynamic_hdr.dovi = None;
                    f.deduce_hdr();
                }
            }
            if !sure && self.access.codec() != Codec::Mpeg2 {
                // Métadonnées HDR et RPU peut-être perdues : ni « PQ sans métadonnées », ni des
                // primaires jugées sans savoir si la vidéo est en Dolby Vision.
                if f.hdr == Some(HdrNature::Pq) {
                    f.hdr = None;
                }
                f.dynamic_hdr.dolby_vision = true;
                if self.enabled.has(SubFamily::Hdr) {
                    for r in [&rule::HDR_PQ_WITHOUT_METADATA, &rule::HDR_PRIMARIES] {
                        sink.unjudged(self.track, s.index, r.def.id, DAMAGED);
                    }
                }
            }
            let first = self.next == 1;
            self.checker.sequence(&s, &f, &mut self.found);
            if first {
                // Le contrôle oublie alors ce qu'il n'a pas jugé avant elle.
                self.unjudged = 0;
            }
            self.counts(sink);
            (self.previous, self.start) = (self.start, self.sent.len());
            self.reasons(sink);
        }
        Ok(())
    }

    /// Entrée `idx` : `bytes` et ce que l'index en dit.
    pub fn entry(
        &mut self,
        idx: u32,
        read: &Read,
        bytes: &[u8],
        from: &Origin<'_>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        if self.closed(idx, read.place, from, sink)? {
            return Ok(());
        }
        self.advance(idx, from.descriptors, from.cancel, sink)?;
        if self.unread {
            self.resume = true;
            return Ok(());
        }
        let discontinuity = read.lost || std::mem::take(&mut self.resume);
        if discontinuity && self.said[0] != Some(self.sequence()) {
            self.missed(2, DAMAGED, sink);
        }
        let au = AuInput {
            decode_idx: idx,
            bytes,
            dts: read.dts,
            pts: read.pts,
            rap: self.access.entry(idx).map_or(RapKind::None, |e| e.rap),
            random_access: read.random_access,
            discontinuity,
            new_time_base: read.new_time_base,
        };
        self.checker.access_unit(&au, &mut self.found);
        let cuts = self.checker.cut().map_or(0, |c| c.entries);
        if cuts > self.cuts {
            self.cuts = cuts;
            self.cut.get_or_insert(read.place);
            self.missed(1, CUT, sink);
        }
        self.messages(from.place, sink)
    }

    /// Entrée `idx` illisible ou trop grande : non jugée.
    pub fn skip(
        &mut self,
        idx: u32,
        place: Place,
        from: &Origin<'_>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        if self.closed(idx, place, from, sink)? {
            return Ok(());
        }
        self.advance(idx, from.descriptors, from.cancel, sink)?;
        self.resume = true;
        self.skipped.add(idx, place);
        self.missed(0, SKIPPED, sink);
        self.messages(from.place, sink)
    }

    /// Au-delà de la dernière séquence délimitée : clôt la conformité, et le dit une fois.
    fn closed(
        &mut self,
        idx: u32,
        place: Place,
        from: &Origin<'_>,
        sink: &mut StoreSink,
    ) -> Result<bool, SyntaxError> {
        let Some(end) = self.end.filter(|e| *e <= idx) else {
            return Ok(false);
        };
        if !self.done {
            self.finish(from.place, sink)?;
            let params = [
                ("limit", Param::UInt(MAX_SEQUENCES as u64)),
                ("first", Param::UInt(end.into())),
            ];
            sink.push(info(&PASS_SEQUENCES_CUT, self.pid, (end, place), params));
            let last = u32::try_from(self.sequences.len()).unwrap_or(u32::MAX);
            self.not_judged(last, false, TOO_MANY, sink);
        }
        Ok(true)
    }

    /// Fin de la piste : derniers constats, et ce que la passe n'a pas pu lire.
    pub fn finish(
        &mut self,
        place: &dyn Fn(u32) -> Result<Place, SyntaxError>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        if std::mem::replace(&mut self.done, true) {
            return Ok(());
        }
        self.checker.finish(&mut self.found);
        self.messages(place, sink)?;
        self.counts(sink);
        self.reasons(sink);
        if let Some(m) = self.skipped.message(self.pid) {
            sink.push(m);
        }
        if let (Some(c), Some(place)) = (self.checker.cut(), self.cut) {
            let params = [
                ("count", Param::UInt(c.entries)),
                ("first", Param::UInt(c.decode_idx.into())),
                ("limit", Param::UInt(MAX_AU_UNITS as u64)),
            ];
            sink.push(info(&PASS_AU_CUT, self.pid, (c.decode_idx, place), params));
        }
        Ok(())
    }

    /// Passe arrêtée : les comptes des constats déjà envoyés sont complétés.
    pub fn stop(&mut self, sink: &mut StoreSink) {
        self.counts(sink);
    }

    /// Envoie les constats levés depuis le dernier appel : un message chacun, et son verdict.
    fn messages(
        &mut self,
        place: &dyn Fn(u32) -> Result<Place, SyntaxError>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        for f in std::mem::take(&mut self.found) {
            // Un constat par compte, dans le même ordre.
            let (key, _) = self.checker.counts()[self.sent.len()];
            debug_assert_eq!((key.rule, key.decode_idx), (f.rule, f.decode_idx));
            let sub = f.rule.sub.as_str();
            let mut m = Message::new(&f.rule.def, f.severity, Family::Video, sub);
            for (name, value) in f.params {
                m = m.param(name, value);
            }
            let m = located(m, self.pid, (f.decode_idx, place(f.decode_idx)?));
            let verdict = Verdict {
                track: self.track,
                seq: key.sequence,
                fact: f.fact,
                rule: f.rule.def.id,
                severity: f.severity,
                count: 1,
            };
            sink.push_with(m, verdict);
            self.sent.push(Sent {
                fact: f.fact,
                severity: f.severity,
                count: 1,
            });
        }
        Ok(())
    }

    /// Envoie les occurrences ajoutées aux constats déjà envoyés.
    fn counts(&mut self, sink: &mut StoreSink) {
        let counts = &self.checker.counts()[self.previous..];
        for ((key, n), sent) in counts.iter().zip(&mut self.sent[self.previous..]) {
            let count = n - sent.count;
            if count > 0 {
                sent.count = *n;
                sink.verdict(Verdict {
                    track: self.track,
                    seq: key.sequence,
                    fact: sent.fact,
                    rule: key.rule.def.id,
                    severity: sent.severity,
                    count,
                });
            }
        }
    }

    /// Envoie les règles que le contrôle n'a pas pu juger.
    fn reasons(&mut self, sink: &mut StoreSink) {
        for u in &self.checker.unjudged()[self.unjudged..] {
            sink.unjudged(self.track, u.sequence, u.rule.def.id, u.why.as_str());
        }
        self.unjudged = self.checker.unjudged().len();
    }

    /// Verdict d'une faute de syntaxe `m`, si son champ est l'origine d'un fait. Une faute due à une
    /// perte de transport (`Message::cause`) n'est pas celle du flux ; l'appelant écarte aussi celles
    /// des entrées suspectes (`Entry::suspect`).
    pub fn of_syntax(&self, m: &Message) -> Option<Verdict> {
        let fact = fact_of_syntax_rule(m.id).filter(|_| m.cause.is_none())?;
        let idx = m.decode_idx?;
        let after = self.sequences.partition_point(|s| s.first <= idx);
        let seq = self.sequences.get(after.checked_sub(1)?)?;
        (idx <= seq.last).then_some(Verdict {
            track: self.track,
            seq: seq.index,
            fact: Some(fact),
            rule: m.id,
            severity: m.severity,
            count: 1,
        })
    }
}

/// Descripteurs vidéo de la PMT pendant une séquence ; `None` : elle y change.
pub(crate) type Descriptors = Option<ma_core::descriptors::VideoDescriptors>;

/// Ce que la passe sait de l'index.
pub(crate) struct Origin<'a> {
    /// Position d'une entrée.
    pub place: &'a dyn Fn(u32) -> Result<Place, SyntaxError>,
    pub descriptors: &'a dyn Fn(&Sequence) -> Result<Descriptors, SyntaxError>,
    pub cancel: &'a dyn Fn() -> bool,
}

/// Réglages d'une analyse, gardés dans sa ligne de `runs` : « conformance=order,profile ».
pub(crate) fn config(enabled: Option<Enabled>) -> String {
    enabled.map_or_else(String::new, |e| {
        let on: Vec<_> = SubFamily::ALL
            .into_iter()
            .filter(|s| e.has(*s))
            .map(SubFamily::as_str)
            .collect();
        format!("conformance={}", on.join(","))
    })
}
