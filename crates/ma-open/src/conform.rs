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
//! `Checker` ([`ma_conform::Why`]) et celles de la passe ([`SKIPPED`], [`UNREACHABLE`], [`CUT`],
//! [`TOO_MANY`], [`NO_FACTS`], [`DAMAGED`], [`ENCRYPTED`]).
//!
//! Un nouvel init (HLS, DASH, fMP4) peut changer le codec de la piste : chaque codec a son `Checker`.
//!
//! **Jeux hors bande** (`avcC`, `hvcC`) : donnés au `Checker` par `parameters`, jamais comme des unités
//! de l'image. Après une image marquée `discontinuity`, ceux en vigueur lui sont redonnés avant la
//! suivante : le `Checker` ne sait pas sinon qu'ils valent encore.

use std::collections::BTreeSet;

use ma_conform::{
    AuInput, Checker, ConfRule, Enabled, Finding, MAX_AU_UNITS, Needs, RULES, SubFamily,
    TrackContext, Why, Wrapping, fact_of_syntax_rule, judges, knows_profile, rule,
};
use ma_core::facts::{FactId, HdrNature, MAX_SEQUENCES, Sequence, VideoFacts};
use ma_core::{
    Codec, Family, LostWhy, Message, MessageSink, MsgDef, Param, ParamKind, RapKind, Severity,
};
use ma_es::StoredParam;
use ma_io::{NetErrorKind, NotCopied};
use ma_store::{MeasuredRow, StoreSink, Verdict};

use crate::messages::{
    PASS_AU_CUT, PASS_AU_SKIPPED, PASS_BEFORE_ACCESS, PASS_ENCRYPTED, PASS_SEGMENTS_UNREACHABLE,
    PASS_SEQUENCES_CUT,
};
use crate::ott::error_code;
use crate::pass_reader::LostSegment;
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
/// des images de la séquence sont dans un segment qui n'est plus joignable ;
const UNREACHABLE: &str = "segment_unreachable";
/// des images de la séquence ont perdu leur début ;
const START_LOST: &str = "start_lost";
/// la première image commence avant la capture : aucune séquence n'en manque.
const CAPTURE_START: &str = "capture_start";
/// le début de la première image est avant la PMT : pas lu, qu'il ait été reçu ou non.
const BEFORE_PMT: &str = "before_pmt";
/// de même, et la PMT arrive aussitôt après le début de la capture : aucune séquence n'en manque.
const NEAR_PMT: &str = "near_pmt";
/// des images d'avant le premier point d'accès citent des jeux de paramètres d'avant la capture : aucune
/// séquence n'en manque ;
const BEFORE_ACCESS: &str = "before_access";
/// de même, et la vidéo n'a aucun point d'accès : rien n'y est jugé.
const NO_ACCESS_POINT: &str = "no_access_point";
/// la piste est chiffrée : aucune de ses images n'est lue.
const ENCRYPTED: &str = "encrypted";
/// profil que les règles ne connaissent pas ([`rule::PROFILE_UNJUDGED`] le dit) : jamais écrite en base,
/// où les faits la disent.
const PROFILE_UNJUDGED: &str = "profile_unjudged";

/// Ce que le contrôle d'une vidéo n'a pas pu juger, toutes séquences réunies : une règle activée, qui vaut
/// pour ce flux, et la raison. Vide : tout l'a été, et l'absence de message dit la vidéo saine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Gap {
    /// `None` : aucune règle en particulier (rien n'a pu être lu, ou la valeur elle-même est perdue).
    pub rule: Option<&'static str>,
    /// Code de la raison, comme en base ([`ma_store::UnjudgedRow`]), ou `profile_unjudged`.
    pub why: &'static str,
}

impl Gap {
    fn of(rule: &ConfRule, why: &'static str) -> Gap {
        Gap {
            rule: Some(rule.def.id),
            why,
        }
    }

    pub(crate) fn whole(why: &'static str) -> Gap {
        Gap { rule: None, why }
    }

    /// Celle d'une piste chiffrée.
    pub(crate) fn encrypted() -> Gap {
        Gap::whole(ENCRYPTED)
    }
}

/// Règles qui jugent une ligne au moins de la fiche d'une séquence, par rang dans [`RULES`].
#[derive(Clone, Copy, Default)]
struct Applicable(u64);

const _: () = assert!(RULES.len() <= 64);

impl Applicable {
    fn new(f: &VideoFacts, wrapping: Wrapping) -> Applicable {
        let on = |r: &ConfRule| r.facts.iter().any(|&x| judges(r, x, f, wrapping));
        let bits = RULES.iter().enumerate().filter(|(_, r)| on(r));
        Applicable(bits.fold(0, |all, (i, _)| all | 1 << i))
    }

    fn has(self, rule: &ConfRule) -> bool {
        let at = RULES.iter().position(|r| r.def.id == rule.def.id);
        at.is_some_and(|i| self.0 & (1 << i) != 0)
    }
}

/// D'où vient la piste, et ce qui la désigne dans un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carrier {
    Ts(u16),
    /// ES brut : une seule vidéo, rien à désigner.
    Raw,
    /// MP4, MOV, fMP4 : `track_ID`.
    Bmff(u32),
}

impl Carrier {
    fn wrapping(self) -> Wrapping {
        match self {
            Carrier::Ts(_) => Wrapping::Ts,
            Carrier::Raw => Wrapping::Raw,
            Carrier::Bmff(_) => Wrapping::Other,
        }
    }

    fn is_ts(self) -> bool {
        matches!(self, Carrier::Ts(_))
    }
}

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

/// Jeux de paramètres reçus hors des octets d'une entrée (NAL sans code de début).
#[derive(Debug, Default)]
pub(crate) struct Sets {
    /// Avant elle.
    pub before: Vec<Vec<u8>>,
    /// Ceux en vigueur après elle, si la base ne peut plus les dire : une perte a pu en changer.
    pub after: Option<Vec<Vec<u8>>>,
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
    pub fn message(&self, of: Carrier) -> Option<Message> {
        let (idx, place) = self.first?;
        let params = [
            ("count", Param::UInt(self.count)),
            ("first", Param::UInt(idx.into())),
        ];
        Some(info(&PASS_AU_SKIPPED, of, (idx, place), params))
    }
}

/// Pourquoi une image d'avant le premier point d'accès n'a pas ses jeux de paramètres, du plus normal au
/// moins normal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Unread {
    /// La capture commence après eux : bord normal.
    #[default]
    Start,
    /// La vidéo commence avant la PMT, qui n'est pas venue aussitôt, ou que rien ne date : ils ont pu passer
    /// avant elle, sans être lus.
    BeforePmt,
    /// Des paquets perdus depuis le début ont pu les emporter.
    Lost,
    /// Aucun point d'accès n'a été lu : rien n'est jugé.
    NoAccess,
}

/// Images d'avant le premier point d'accès dont les jeux de paramètres manquent : non jugées.
#[derive(Default)]
pub(crate) struct Early {
    images: Skipped,
    why: Unread,
}

impl Early {
    pub fn add(&mut self, idx: u32, place: Place, why: Unread) {
        self.images.add(idx, place);
        self.why = self.why.max(why);
    }

    /// La moins normale de leurs raisons ; `None` : aucune image. `found` : la vidéo a un point d'accès.
    pub fn why(&self, found: bool) -> Option<Unread> {
        self.images.first?;
        Some(if found { self.why } else { Unread::NoAccess })
    }

    /// Le message qui les dit ; `None` : aucune.
    pub fn message(&self, of: Carrier, found: bool) -> Option<Message> {
        let (idx, place) = self.images.first?;
        let access = match self.why(found)? {
            Unread::Start => "later",
            Unread::BeforePmt => "before_pmt",
            Unread::Lost => "lost",
            Unread::NoAccess => "none",
        };
        let params = [
            ("count", Param::UInt(self.images.count)),
            ("first", Param::UInt(idx.into())),
            ("access", Param::Text(access.into())),
        ];
        Some(info(&PASS_BEFORE_ACCESS, of, (idx, place), params))
    }
}

/// Entrées d'une piste dont le segment n'est plus joignable.
#[derive(Default)]
pub(crate) struct Unreachable {
    images: Skipped,
    /// Le 1er segment perdu, le dernier vu, et leur nombre.
    first: Option<LostSegment>,
    last: Option<u32>,
    segments: u64,
}

impl Unreachable {
    pub fn add(&mut self, idx: u32, place: Place, lost: LostSegment) {
        self.images.add(idx, place);
        if self.last.replace(lost.index) != Some(lost.index) {
            self.segments += 1;
        }
        self.first.get_or_insert(lost);
    }

    /// Le message qui les dit, avec la cause de la 1re perte ; `None` : aucune.
    pub fn message(&self, of: Carrier) -> Option<Message> {
        let ((idx, place), lost) = (self.images.first?, self.first.as_ref()?);
        let (error, status) = error_code(&lost.kind);
        let params = [
            ("count", Param::UInt(self.images.count)),
            ("first", Param::UInt(idx.into())),
            ("segments", Param::UInt(self.segments)),
            ("number", Param::UInt(lost.number)),
            ("error", Param::Text(error.into())),
            ("status", Param::UInt(status)),
            ("advice", Param::Text(advice(lost).into())),
        ];
        Some(info(&PASS_SEGMENTS_UNREACHABLE, of, (idx, place), params))
    }
}

/// Ce qui peut rendre lisible un segment perdu ; `none` : rien de connu.
fn advice(lost: &LostSegment) -> &'static str {
    match lost.kind {
        NetErrorKind::NotCopied(NotCopied::Pending) => "complete",
        NetErrorKind::CopyAltered => "remake",
        NetErrorKind::NotCopied(_) => "none",
        _ if lost.settled => "none",
        _ => "server",
    }
}

/// Message de la passe elle-même.
fn info<const N: usize>(
    def: &MsgDef,
    of: Carrier,
    at: (u32, Place),
    params: [(&'static str, Param); N],
) -> Message {
    let mut m = Message::new(def, Severity::Info, Family::Video, SUB_FAMILY);
    for (name, value) in params {
        m = m.param(name, value);
    }
    located(m, of, at)
}

fn located(m: Message, of: Carrier, (idx, place): (u32, Place)) -> Message {
    let mut m = owned(m, of).at(place.offset).frame(idx);
    if let Some(n) = place.packet {
        m = m.packet(n);
    }
    m
}

fn owned(m: Message, of: Carrier) -> Message {
    match of {
        Carrier::Ts(pid) => m.pid(pid),
        Carrier::Raw => m,
        Carrier::Bmff(track) => m.on_track(track),
    }
}

/// Règles qu'une piste peut enfreindre, hors de celles qui ne lisent que les faits si `stream`.
fn rules(of: Carrier, enabled: Enabled, stream: bool) -> impl Iterator<Item = &'static ConfRule> {
    let of_ts = |r: &ConfRule| matches!(r.sub, SubFamily::Systems | SubFamily::Dvb);
    RULES.iter().copied().filter(move |r| {
        enabled.has(r.sub) && (of.is_ts() || !of_ts(r)) && !(stream && r.needs == Needs::Params)
    })
}

/// Piste chiffrée `track` : aucune image lue, aucune règle jugée ; le dit.
pub(crate) fn encrypted(
    (track, of): (u32, Carrier),
    enabled: Option<Enabled>,
    sink: &mut StoreSink,
) {
    let m = Message::new(&PASS_ENCRYPTED, Severity::Info, Family::Video, SUB_FAMILY)
        .param("track", Param::UInt(track.into()));
    sink.push(owned(m, of));
    for r in enabled.into_iter().flat_map(|e| rules(of, e, false)) {
        sink.unjudged(track, 0, r.def.id, ENCRYPTED);
    }
}

fn checker(codec: Codec, of: Carrier, enabled: Enabled) -> Checker {
    let ctx = TrackContext {
        codec,
        wrapping: of.wrapping(),
        descriptors: None,
        dovi: None,
    };
    Checker::new(&ctx, enabled)
}

/// Conformité d'une piste.
#[allow(clippy::struct_excessive_bools)] // marques indépendantes
pub(crate) struct Conform {
    track: u32,
    of: Carrier,
    enabled: Enabled,
    access: SyntaxAccess,
    checker: Checker,
    /// Codec du `Checker` : celui des images en cours.
    codec: Codec,
    /// Le `Checker` n'a encore ouvert aucune séquence.
    fresh: bool,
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
    unreachable: Unreachable,
    /// Dernière séquence dont une entrée a été dite non jugée, par raison ([`Self::missed`]).
    said: Vec<(&'static str, u32)>,
    /// 1re entrée coupée ; entrées coupées vues par le `Checker` en cours, et par les précédents.
    cut: Option<(u32, Place)>,
    cuts: u64,
    old_cuts: u64,
    found: Vec<Finding>,
    sent: Vec<Sent>,
    /// 1ers constats de la séquence précédente (leurs comptes peuvent encore croître) et de celle en
    /// cours.
    previous: usize,
    start: usize,
    unjudged: usize,
    /// De même, valeurs mesurées déjà envoyées.
    measured: usize,
    done: bool,
    /// Par rang de séquence ; absente : séquence sans faits.
    applicable: Vec<Applicable>,
    gaps: BTreeSet<Gap>,
}

impl Conform {
    /// Conformité de la piste `track`, lue par `access`. Parcourt ses jeux de paramètres pour
    /// délimiter ses séquences.
    pub fn new(
        access: SyntaxAccess,
        (track, of): (u32, Carrier),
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
        let codec = access.codec();
        Ok(Conform {
            track,
            of,
            enabled,
            checker: checker(codec, of, enabled),
            codec,
            fresh: true,
            access,
            sequences: s.list,
            end,
            next: 0,
            unread: false,
            resume: false,
            skipped: Skipped::default(),
            unreachable: Unreachable::default(),
            said: Vec::new(),
            cut: None,
            cuts: 0,
            old_cuts: 0,
            found: Vec::new(),
            sent: Vec::new(),
            previous: 0,
            start: 0,
            unjudged: 0,
            measured: 0,
            done: false,
            applicable: Vec::new(),
            gaps: BTreeSet::new(),
        })
    }

    /// Séquence en cours (0 avant la 1re).
    fn sequence(&self) -> u32 {
        u32::try_from(self.next.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// Dit les règles de la séquence `seq` non jugées, pour la raison `why`.
    fn not_judged(&mut self, seq: u32, stream: bool, why: &'static str, sink: &mut StoreSink) {
        let mut any = false;
        for r in rules(self.of, self.enabled, stream) {
            sink.unjudged(self.track, seq, r.def.id, why);
            any |= self.gap(seq, r, why);
        }
        if !any {
            // Aucune règle à nommer, mais des images n'ont pas été jugées.
            self.gaps.insert(Gap::whole(why));
        }
    }

    /// Retient que `rule` n'a pas été jugée, si elle vaut pour la séquence `seq` ; rend si c'est le cas.
    fn gap(&mut self, seq: u32, rule: &ConfRule, why: &'static str) -> bool {
        let of = usize::try_from(seq)
            .ok()
            .and_then(|i| self.applicable.get(i));
        let on = of.is_some_and(|a| a.has(rule));
        if on {
            self.gaps.insert(Gap::of(rule, why));
        }
        on
    }

    /// Règles qui valent pour la séquence `seq`, de faits `f`.
    fn applies(&mut self, seq: u32, f: &VideoFacts) {
        let at = usize::try_from(seq).unwrap_or(usize::MAX);
        if at >= MAX_SEQUENCES {
            return;
        }
        if self.applicable.len() <= at {
            self.applicable.resize(at + 1, Applicable::default());
        }
        self.applicable[at] = Applicable::new(f, self.of.wrapping());
        if self.enabled.has(SubFamily::Profile) && f.profile.is_some() && !knows_profile(f) {
            for r in [&rule::PROFILE_TOOL, &rule::PROFILE_CONSTRAINT] {
                self.gaps.insert(Gap::of(r, PROFILE_UNJUDGED));
            }
        }
    }

    /// Des images d'avant le premier point d'accès n'ont pas été jugées, et pourquoi. Seul le bord normal est
    /// sans effet sur le verdict.
    pub fn before_access(&mut self, why: Unread) {
        self.gaps.insert(Gap::whole(match why {
            Unread::Start => BEFORE_ACCESS,
            Unread::BeforePmt => BEFORE_PMT,
            Unread::Lost => DAMAGED,
            Unread::NoAccess => NO_ACCESS_POINT,
        }));
    }

    /// Ce qui n'a pas été jugé, une fois la piste finie ([`Self::finish`]).
    pub fn gaps(&self) -> Vec<Gap> {
        self.gaps.iter().copied().collect()
    }

    /// Une entrée de la séquence en cours n'a pas été lue, ou pas en entier : dit une fois que les
    /// règles du flux y sont incomplètes. Avant la 1re séquence, il n'y a rien à en dire.
    fn missed(&mut self, why: &'static str, sink: &mut StoreSink) {
        if self.next == 0 {
            return;
        }
        let seq = self.sequence();
        if !self.is_said(why) {
            self.said.retain(|s| s.0 != why);
            self.said.push((why, seq));
            self.not_judged(seq, true, why, sink);
        }
    }

    fn is_said(&self, why: &'static str) -> bool {
        self.said.contains(&(why, self.sequence()))
    }

    /// Le codec de l'entrée `idx` n'est plus celui du `Checker` (nouvel init) : le clôt, et en ouvre
    /// un autre, qui ne juge rien avant sa 1re séquence.
    fn turn(
        &mut self,
        idx: u32,
        place: &dyn Fn(u32) -> Result<Place, SyntaxError>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        let codec = self.access.codec_at(idx);
        if codec == self.codec {
            return Ok(());
        }
        self.close(place, sink)?;
        self.checker = checker(codec, self.of, self.enabled);
        self.codec = codec;
        self.fresh = true;
        self.unread = true;
        self.resume = false;
        self.sent.clear();
        (self.previous, self.start) = (0, 0);
        (self.unjudged, self.measured) = (0, 0);
        self.old_cuts += std::mem::take(&mut self.cuts);
        Ok(())
    }

    /// Derniers constats du `Checker`.
    fn close(
        &mut self,
        place: &dyn Fn(u32) -> Result<Place, SyntaxError>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        self.checker.finish(&mut self.found);
        self.messages(place, sink)?;
        self.counts(sink);
        self.reasons(sink);
        Ok(())
    }

    /// Jeux de paramètres `sets` reçus hors des images, dans l'ordre.
    fn parameters(&mut self, sets: &[Vec<u8>]) {
        if sets.is_empty() {
            return;
        }
        // Le `Checker` ne lit que leurs octets et leur ordre.
        let sets: Vec<_> = (0u32..)
            .zip(sets)
            .map(|(serial, bytes)| StoredParam {
                kind: ParamKind::Sps,
                id: 0,
                serial,
                dep: None,
                decode_idx: 0,
                offset: 0,
                bytes,
            })
            .collect();
        self.checker.parameters(&sets);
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
            let read = match read {
                // Séquence à cheval sur deux codecs : ces faits ne sont pas ceux de ses 1res images.
                SequenceFacts::Sure(f) | SequenceFacts::Partial(f) if f.codec() != self.codec => {
                    SequenceFacts::Unread
                }
                r => r,
            };
            self.unread = matches!(read, SequenceFacts::Unread | SequenceFacts::Doubtful(_));
            let (mut f, sure) = match read {
                SequenceFacts::Sure(f) => (f, true),
                SequenceFacts::Partial(f) => (f, false),
                SequenceFacts::Doubtful(f) => {
                    self.applies(s.index, &f);
                    self.not_judged(s.index, false, DAMAGED, sink);
                    continue;
                }
                SequenceFacts::Unread => {
                    self.not_judged(s.index, false, NO_FACTS, sink);
                    continue;
                }
            };
            if self.of.is_ts() {
                let d = descriptors(&s)?;
                self.checker.descriptors(d.as_ref());
                if d.is_none() {
                    f.dynamic_hdr.dovi = None;
                    f.deduce_hdr();
                }
            }
            self.applies(s.index, &f);
            if !sure && self.codec != Codec::Mpeg2 {
                // Métadonnées HDR et RPU peut-être perdues : ni « PQ sans métadonnées », ni des
                // primaires jugées sans savoir si la vidéo est en Dolby Vision.
                if f.hdr == Some(HdrNature::Pq) {
                    f.hdr = None;
                }
                f.dynamic_hdr.dolby_vision = true;
                if self.enabled.has(SubFamily::Hdr) {
                    for r in [&rule::HDR_PQ_WITHOUT_METADATA, &rule::HDR_PRIMARIES] {
                        sink.unjudged(self.track, s.index, r.def.id, DAMAGED);
                        self.gap(s.index, r, DAMAGED);
                    }
                }
                self.gaps.insert(Gap::whole(DAMAGED));
            }
            let first = std::mem::take(&mut self.fresh);
            self.checker.sequence(&s, &f, &mut self.found);
            if first {
                // Le contrôle oublie alors ce qu'il n'a pas jugé avant elle.
                (self.unjudged, self.measured) = (0, 0);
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
        (bytes, sets): (&[u8], &Sets),
        from: &Origin<'_>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        if self.closed(idx, read.place, from, sink)? {
            return Ok(());
        }
        self.turn(idx, from.place, sink)?;
        self.advance(idx, from.descriptors, from.cancel, sink)?;
        self.parameters(&sets.before);
        if self.unread {
            if self.fresh {
                // Aucune séquence depuis le changement de codec.
                self.missed(NO_FACTS, sink);
            }
            self.resume = true;
            return Ok(());
        }
        // Ce qui manque avant la 1re image d'une séquence n'est pas perdu pour elle.
        let opens = (self.next.checked_sub(1)).is_some_and(|n| self.sequences[n].first == idx);
        let resume = std::mem::take(&mut self.resume);
        let discontinuity = read.lost || resume;
        let said = [SKIPPED, UNREACHABLE, START_LOST, BEFORE_PMT];
        if (read.lost || (resume && !opens)) && !said.iter().any(|w| self.is_said(w)) {
            self.missed(DAMAGED, sink);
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
        if discontinuity {
            if let Some(known) = &sets.after {
                self.parameters(known);
            } else {
                let in_force = (from.in_force)(idx)?;
                self.parameters(&in_force);
            }
        }
        let cuts = self.checker.cut().map_or(0, |c| c.entries);
        if cuts > self.cuts {
            self.cuts = cuts;
            self.cut.get_or_insert((idx, read.place));
            self.missed(CUT, sink);
        }
        self.messages(from.place, sink)
    }

    /// Entrée `idx` illisible ou trop grande, ou dont le segment `lost` n'est plus joignable : non
    /// jugée.
    pub fn skip(
        &mut self,
        idx: u32,
        (place, lost): (Place, Option<LostSegment>),
        from: &Origin<'_>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        if self.closed(idx, place, from, sink)? {
            return Ok(());
        }
        self.turn(idx, from.place, sink)?;
        self.advance(idx, from.descriptors, from.cancel, sink)?;
        self.resume = true;
        if let Some(lost) = lost {
            self.unreachable.add(idx, place, lost);
            self.missed(UNREACHABLE, sink);
        } else {
            self.skipped.add(idx, place);
            self.missed(SKIPPED, sink);
        }
        self.messages(from.place, sink)
    }

    /// Entrée `idx`, au début perdu pour la raison `why` : ni lue, ni jugée. Un bord normal
    /// de la capture n'est rien pour les suivantes.
    pub fn start_lost(
        &mut self,
        idx: u32,
        (place, why): (Place, LostWhy),
        from: &Origin<'_>,
        sink: &mut StoreSink,
    ) -> Result<(), SyntaxError> {
        if self.closed(idx, place, from, sink)? {
            return Ok(());
        }
        let code = match why {
            LostWhy::CaptureStart | LostWhy::NearPmt => {
                let near = why == LostWhy::NearPmt;
                let code = if near { NEAR_PMT } else { CAPTURE_START };
                self.gaps.insert(Gap::whole(code));
                return Ok(());
            }
            LostWhy::BeforePmt => BEFORE_PMT,
            LostWhy::SliceStart | LostWhy::PesStart | LostWhy::Nothing => START_LOST,
        };
        self.turn(idx, from.place, sink)?;
        self.advance(idx, from.descriptors, from.cancel, sink)?;
        self.resume = true;
        if self.next == 0 {
            self.gaps.insert(Gap::whole(code));
        }
        self.missed(code, sink);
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
            sink.push(info(&PASS_SEQUENCES_CUT, self.of, (end, place), params));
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
        if self.sequences.is_empty() {
            self.gaps.insert(Gap::whole(NO_FACTS));
        }
        self.close(place, sink)?;
        let skipped = self.skipped.message(self.of);
        for m in skipped.into_iter().chain(self.unreachable.message(self.of)) {
            sink.push(m);
        }
        if let Some(at) = self.cut {
            let params = [
                ("count", Param::UInt(self.old_cuts + self.cuts)),
                ("first", Param::UInt(at.0.into())),
                ("limit", Param::UInt(MAX_AU_UNITS as u64)),
            ];
            sink.push(info(&PASS_AU_CUT, self.of, at, params));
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
            let m = located(m, self.of, (f.decode_idx, place(f.decode_idx)?));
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

    /// Envoie les règles que le contrôle n'a pas pu juger, et les valeurs mesurées.
    fn reasons(&mut self, sink: &mut StoreSink) {
        for u in &self.checker.unjudged()[self.unjudged..] {
            sink.unjudged(self.track, u.sequence, u.rule.def.id, u.why.as_str());
        }
        let new: Vec<_> = self.checker.unjudged()[self.unjudged..].to_vec();
        for u in new {
            // Un descripteur absent est permis ; muet sur un fait, il a servi aux autres. Une règle qui n'avait
            // rien à comparer est sans objet.
            if !matches!(u.why, Why::NoDescriptor | Why::NotCompared) && u.why.only_fact().is_none()
            {
                self.gap(u.sequence, u.rule, u.why.as_str());
            }
        }
        self.unjudged = self.checker.unjudged().len();
        for m in &self.checker.measured()[self.measured..] {
            let row = MeasuredRow {
                seq: m.sequence,
                max_bps: m.max_bps,
                rap_max: m.rap_max,
                rap_mean: m.rap_mean,
            };
            sink.measured(self.track, row);
        }
        self.measured = self.checker.measured().len();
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
    /// Jeux de paramètres en vigueur après une entrée, s'ils peuvent venir d'hors du flux.
    pub in_force: &'a dyn Fn(u32) -> Result<Vec<Vec<u8>>, SyntaxError>,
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

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;

    /// Le conseil peut toujours marcher : rien à relancer dans une copie qui redira la même chose.
    #[covers("COPY.OPEN.01")]
    #[test]
    fn advice_can_work() {
        let of = |kind, settled| {
            advice(&LostSegment {
                index: 0,
                number: 0,
                kind,
                settled,
            })
        };
        let not_copied = |why| of(NetErrorKind::NotCopied(why), true);
        assert_eq!(not_copied(NotCopied::Pending), "complete");
        for why in [
            NotCopied::Unlisted,
            NotCopied::NotMedia,
            NotCopied::Unreadable,
            NotCopied::Place,
            NotCopied::Uncopiable,
        ] {
            assert_eq!(not_copied(why), "none");
        }
        assert_eq!(of(NetErrorKind::CopyAltered, true), "remake");
        // 404 noté par la copie, ou rendu à l'instant par un serveur.
        assert_eq!(of(NetErrorKind::Status(404), true), "none");
        assert_eq!(of(NetErrorKind::Status(404), false), "server");
        assert_eq!(of(NetErrorKind::Timeout, false), "server");
    }
}
