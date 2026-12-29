//! Conformité vidéo : juge un flux H.264, HEVC ou MPEG-2 contre les obligations de sa norme.
//!
//! [`Checker`] reçoit, dans l'ordre de décodage, les faits de chaque séquence
//! ([`Checker::sequence`]) et les octets de chaque entrée d'index ([`Checker::access_unit`]) ; il
//! rend des [`Finding`], jamais de texte. Une règle qui se répète d'image en image donne **un**
//! constat par séquence, règle et cause (l'outil, le drapeau, la raison), puis un compte
//! ([`Checker::counts`]).
//!
//! **Une entrée peut porter deux images** (paire de trames) : elle est découpée en access units
//! avant d'être jugée, selon H.264 §7.4.1.2.3, H.265 §7.4.2.4.4 et H.262 §6.1.1.
//!
//! **Ce qui n'est pas jugé** : l'ordre des unités d'une entrée où des octets ont été perdus
//! ([`AuInput::discontinuity`]) : la faute serait celle de la transmission ; un jeu de paramètres
//! absent, dès qu'il a pu passer avant le début de la capture ou dans une perte ; l'ordre des
//! unités et de sortie H.264 d'un flux SVC ou MVC ; les POC lus après une perte, jusqu'à ce que les
//! jeux de paramètres reviennent.

mod dvb;
mod dvb_formats;
mod hdr;
mod level;
mod log;
mod messages;
mod order;
mod output;
mod profile;
pub mod rule;
mod scope;
mod systems;
pub mod tables;

#[cfg(test)]
mod tests;

use ma_core::descriptors::VideoDescriptors;
use ma_core::facts::{FactId, FactSource, Sequence, VideoFacts};
use ma_core::hdr::DoviConfig;
use ma_core::{Codec, Param, RapKind, Severity};
use ma_es::StoredParam;

pub use level::{dpb_pictures, hbr_factor};
pub use log::Measured;
use log::{Log, Sink};
pub use rule::{ConfRule, Enabled, MESSAGES, Needs, RULES, SubFamily, fact_of_syntax_rule};
pub use scope::{judges, knows_profile};

/// Unités examinées au plus par entrée d'index ; voir [`Checker::cut`].
pub const MAX_AU_UNITS: usize = 65_536;

/// Transport du flux élémentaire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wrapping {
    Ts,
    /// MP4, MOV, fMP4.
    Other,
    /// Flux élémentaire brut : rien n'y est déclaré hors du flux.
    Raw,
}

/// Descripteurs vidéo de la PMT, tels qu'une séquence peut leur être comparée.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Declared {
    /// Aucune PMT lue.
    Unread,
    One(VideoDescriptors),
    /// La PMT a changé pendant la séquence : aucune version ne vaut pour toutes ses images.
    Changed,
}

impl Declared {
    fn of(ctx: &TrackContext<'_>) -> Declared {
        ctx.descriptors
            .map_or(Declared::Unread, |d| Declared::One(*d))
    }

    /// Ceux à comparer ; tous absents s'il n'y en a pas.
    pub fn get(&self) -> VideoDescriptors {
        match self {
            Declared::One(d) => *d,
            Declared::Unread | Declared::Changed => VideoDescriptors::default(),
        }
    }

    pub fn changed(&self) -> bool {
        matches!(self, Declared::Changed)
    }
}

/// Ce que l'on sait de la piste avant de lire le flux.
#[derive(Debug, Clone, Copy)]
pub struct TrackContext<'a> {
    pub codec: Codec,
    pub wrapping: Wrapping,
    /// TS : ceux de la PMT, même tous absents ; `None` : aucune PMT lue, ou hors d'un TS. Ils sont
    /// comparés à toutes les séquences, jusqu'à [`Checker::descriptors`].
    pub descriptors: Option<&'a VideoDescriptors>,
    pub dovi: Option<DoviConfig>,
}

/// Entrée d'index à juger.
#[derive(Debug, Clone, Copy)]
pub struct AuInput<'a> {
    pub decode_idx: u32,
    /// Annex B (H.264, HEVC) ou flux MPEG-2.
    pub bytes: &'a [u8],
    /// 90 kHz.
    pub dts: Option<i64>,
    /// 90 kHz ; `None` : absent du flux (jamais une valeur estimée).
    pub pts: Option<i64>,
    pub rap: RapKind,
    /// `random_access_indicator` ; `None` hors d'un TS.
    pub random_access: Option<bool>,
    /// Des octets ont été perdus dans l'entrée ou juste avant elle, ou le flux y est coupé.
    pub discontinuity: bool,
    /// Une nouvelle base de temps annoncée (`discontinuity_indicator` sur le PCR) commence à
    /// l'entrée : ses temps ne se comparent pas à ceux d'avant. Aucun octet n'est perdu pour autant.
    pub new_time_base: bool,
}

/// Constat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: &'static ConfRule,
    /// Un de `rule.facts`.
    pub fact: Option<FactId>,
    pub severity: Severity,
    pub decode_idx: u32,
    /// Champ en cause ; `None` : la faute n'est pas dans un champ d'un jeu de paramètres.
    pub field: Option<FactSource>,
    pub params: Vec<(&'static str, Param)>,
}

/// Contrôle d'une piste.
///
/// Appels, dans l'ordre : [`Checker::parameters`] s'il y a des jeux hors du flux, puis pour chaque
/// séquence [`Checker::sequence`] et ses [`Checker::access_unit`], enfin [`Checker::finish`]. Les
/// séquences seules suffisent aux règles des paramètres ([`Needs::Params`], et [`Needs::Both`]
/// avant que le flux ne les complète) ; sans elles, tout le flux compte pour une séquence, dont le
/// niveau n'est pas jugé. Les constats qui demandent toute la séquence (cadence, débit mesuré) sont rendus
/// à l'ouverture de la suivante, ou par [`Checker::finish`].
pub struct Checker {
    codec: Codec,
    wrapping: Wrapping,
    stream: Stream,
    level: level::Level,
    output: Option<output::Output>,
    hdr: hdr::Hdr,
    /// Dans un TS seulement.
    systems: Option<systems::Systems>,
    /// Mesure aussi l'intervalle entre points d'accès, quels que soient le conteneur et les réglages.
    dvb: dvb::Dvb,
    /// Descripteurs de la prochaine séquence, s'ils changent.
    declared: Option<Declared>,
    /// Une séquence a été ouverte.
    opened: bool,
    log: Log,
    cut: Option<Cut>,
}

/// Lecture du flux, par norme.
enum Stream {
    Avc(Box<order::Avc>),
    Hevc(Box<order::Hevc>),
    Mpeg2(Box<order::Mpeg2>),
}

impl Checker {
    #[must_use]
    pub fn new(ctx: &TrackContext<'_>, enabled: Enabled) -> Checker {
        let ts = ctx.wrapping == Wrapping::Ts;
        let judged = ts && enabled.has(SubFamily::Dvb);
        // Hors d'un TS, la sous-famille est sans objet.
        let enabled = enabled.with(SubFamily::Dvb, judged);
        Checker {
            codec: ctx.codec,
            wrapping: ctx.wrapping,
            stream: match ctx.codec {
                Codec::H264 => Stream::Avc(Box::default()),
                Codec::Hevc => {
                    let mut s = Box::<order::Hevc>::default();
                    s.transfers = judged;
                    Stream::Hevc(s)
                }
                Codec::Mpeg2 => Stream::Mpeg2(Box::default()),
            },
            level: level::Level::default(),
            output: output::Output::new(ctx.codec),
            hdr: hdr::Hdr::new(ctx),
            systems: (ts && enabled.has(SubFamily::Systems)).then(|| systems::Systems::new(ctx)),
            dvb: dvb::Dvb::new(ctx, judged),
            declared: None,
            opened: false,
            log: Log::new(enabled, ctx.codec),
            cut: None,
        }
    }

    /// Jeux de paramètres hors bande (`avcC`, `hvcC`), ou reçus avant la 1re access unit.
    ///
    /// À rappeler avec les jeux en vigueur à chaque [`AuInput::discontinuity`] d'un flux dont les
    /// jeux sont hors bande, après cette entrée et avant la suivante (avant elle, ils ne valent pas si le flux
    /// porte aussi des jeux : l'entrée abîmée a pu en changer) : le contrôle ne sait pas sinon qu'ils
    /// valent encore, et l'ordre de sortie n'est plus jugé ([`Why::SetsLost`]).
    pub fn parameters(&mut self, sets: &[StoredParam<'_>]) {
        let mut sets: Vec<_> = sets.iter().collect();
        sets.sort_by_key(|p| p.serial);
        for p in sets {
            if let Some(o) = &mut self.output {
                o.parameter(p.bytes);
            }
            match &mut self.stream {
                Stream::Avc(s) => s.parameter(p.bytes),
                Stream::Hevc(s) => s.parameter(p.bytes),
                Stream::Mpeg2(s) => {
                    // Bloc de séquence : 1re unité sans code de début, les suivantes avec.
                    let mut block = vec![0, 0, 1];
                    block.extend_from_slice(p.bytes);
                    let mut it = ma_es::units(Codec::Mpeg2, &block).peekable();
                    while let Some((_, u)) = it.next() {
                        let whole = it.peek().is_some() || u.len() < ma_es::MAX_HEADER_BYTES;
                        s.parameter(u, whole);
                    }
                }
            }
        }
    }

    /// Descripteurs vidéo de la PMT en vigueur pendant les séquences ouvertes ensuite, jusqu'au
    /// prochain appel ; `None` : la PMT change pendant la séquence. Rien ne leur est alors comparé
    /// ([`Why::PmtChanged`]). Sans effet hors d'un TS.
    ///
    /// Une version de la PMT ne vaut que pour les images de son temps : ses descripteurs, comparés à
    /// une autre partie du flux, accuseraient une vidéo conforme.
    pub fn descriptors(&mut self, of_the_pmt: Option<&VideoDescriptors>) {
        self.declared = Some(of_the_pmt.map_or(Declared::Changed, |d| Declared::One(*d)));
    }

    /// Ouvre la séquence `seq` : ses constats et ses comptes sont les siens.
    pub fn sequence(&mut self, seq: &Sequence, facts: &VideoFacts, out: &mut Vec<Finding>) {
        let mut sink = Sink {
            log: &mut self.log,
            out,
            idx: seq.first,
            quiet: false,
        };
        self.level.close(&mut sink);
        self.hdr.close(self.codec, &mut sink);
        if let Some(o) = &mut self.output {
            o.close(sink.log.sequence(), &mut sink);
        }
        match &mut self.stream {
            Stream::Avc(s) => s.close(&mut sink),
            Stream::Hevc(s) => s.close_picture(&mut sink),
            Stream::Mpeg2(_) => {}
        }
        if let Some(s) = &mut self.systems {
            s.close(&mut sink);
        }
        if let Stream::Mpeg2(s) = &mut self.stream {
            s.display.close(sink.log.sequence(), &mut sink);
        }
        self.dvb.close(&mut sink);
        if !std::mem::replace(&mut self.opened, true) {
            // Les images lues avant la 1re séquence ne sont d'aucune.
            sink.log.forget();
        }
        sink.log.open_sequence(seq.index);
        if let Some(d) = self
            .declared
            .take()
            .filter(|_| self.wrapping == Wrapping::Ts)
        {
            self.hdr.declare(d);
            if let Some(s) = &mut self.systems {
                s.descriptors = d;
            }
            self.dvb.descriptors = d;
        }
        #[cfg(test)]
        let before = sink.out.len();
        profile::judge_facts(facts, &mut sink);
        self.level.open(facts, &mut sink);
        self.hdr.open(facts, &mut sink);
        if let Some(s) = &mut self.systems {
            s.open(facts, &mut sink);
        }
        self.dvb.open(facts, &mut sink);
        #[cfg(test)]
        tests::in_scope(&sink.out[before..], facts, self.wrapping);
        if let Some(o) = &mut self.output {
            o.open(facts);
        }
        if let Stream::Hevc(s) = &mut self.stream {
            s.open_sequence(self.level.segments);
        }
    }

    pub fn access_unit(&mut self, au: &AuInput<'_>, out: &mut Vec<Finding>) {
        let mut sink = Sink {
            log: &mut self.log,
            out,
            idx: au.decode_idx,
            quiet: au.discontinuity,
        };
        let mut all = ma_es::units(self.codec, au.bytes).map(|(_, u)| u);
        let cut: Vec<&[u8]> = all.by_ref().take(MAX_AU_UNITS).collect();
        let units = cut.iter().copied();
        let mut read = match &mut self.stream {
            Stream::Avc(s) => {
                // Une image à répéter ne compte que si aucun temps ne la date.
                s.timing = au.dts.is_none();
                s.entry(units, &mut sink)
            }
            Stream::Hevc(s) => s.entry(units, &mut sink),
            Stream::Mpeg2(s) => {
                s.display.time(au);
                s.entry(units, &mut sink);
                output::Entry {
                    repeats: s.repeats,
                    ..output::Entry::default()
                }
            }
        };
        // Une image non comprise peut n'être qu'une trame : la cadence mesurée n'accuse pas sur un doute.
        let lone_field = match &read.pictures[..] {
            [] => true,
            [one] => one.field.is_some(),
            _ => false,
        };
        self.level.picture(au, lone_field);
        let access = matches!(&self.stream, Stream::Mpeg2(s) if s.access);
        let next = all.next();
        let whole = next.is_none();
        // Au-delà de la borne, les jeux de paramètres comptent encore pour les images suivantes.
        for u in next.into_iter().chain(all) {
            match &mut self.stream {
                Stream::Avc(s) if matches!(u[0] & 0x1F, 7 | 8) => s.parameter(u),
                Stream::Hevc(s) if matches!(u[0] >> 1 & 0x3F, 32..=34) => s.parameter(u),
                _ => {}
            }
        }
        read.broken |= !whole;
        if read.repeats {
            self.level.repeated();
        }
        if let Some(o) = &mut self.output
            && o.entry(au, &read, &mut sink)
        {
            match &mut self.stream {
                Stream::Avc(s) => s.poc = ma_h264::PocState::default(),
                Stream::Hevc(s) => s.poc = ma_h265::PocState::default(),
                Stream::Mpeg2(_) => {}
            }
        }
        self.hdr.entry(self.codec, &read, &mut sink);
        if let Some(s) = &mut self.systems {
            s.entry(&read, &mut sink);
        }
        self.dvb.entry(au, &read, access, &mut sink);
        if !whole {
            self.hdr.entry_cut();
            if let Stream::Hevc(s) = &mut self.stream {
                s.entry_cut();
            }
            let cut = self.cut.get_or_insert(Cut {
                decode_idx: au.decode_idx,
                entries: 0,
            });
            cut.entries += 1;
        }
    }

    /// Fin du flux. Les unités de tête restées sans slice à la fin de la dernière entrée ne sont
    /// pas jugées : elles peuvent ouvrir une image que la fin du fichier a coupée.
    pub fn finish(&mut self, out: &mut Vec<Finding>) {
        let mut sink = Sink {
            log: &mut self.log,
            out,
            idx: 0,
            quiet: false,
        };
        self.level.finish(self.codec, &mut sink);
        self.hdr.close(self.codec, &mut sink);
        if let Some(o) = &mut self.output {
            o.close(sink.log.sequence(), &mut sink);
        }
        match &mut self.stream {
            Stream::Avc(s) => s.close(&mut sink),
            Stream::Hevc(s) => s.close_picture(&mut sink),
            Stream::Mpeg2(_) => {}
        }
        if let Some(s) = &mut self.systems {
            s.close(&mut sink);
            s.finish(&mut sink);
        }
        if let Stream::Mpeg2(s) = &mut self.stream {
            s.display.close(sink.log.sequence(), &mut sink);
        }
        self.dvb.close(&mut sink);
        self.dvb.finish(&mut sink);
    }

    /// Occurrences de chaque constat, dans l'ordre où ils ont été levés : des images, ou 1 pour
    /// une faute des paramètres de la séquence.
    #[must_use]
    pub fn counts(&self) -> &[(CountKey, u64)] {
        self.log.counts()
    }

    /// Règles `vid-level-*`, `vid-output-*`, `vid-sys-*` et `vid-dvb-*` qui n'ont pas pu être
    /// jugées : sans constat, elles ne sont pas pour autant tenues. Celles d'un TS n'y entrent
    /// jamais hors d'un TS, où elles sont sans objet. Complet après [`Checker::finish`] ; une séquence y entre quand elle finit.
    ///
    /// Une règle qui n'y est pas a été jugée sur ce que le flux permettait, pas forcément sur toute
    /// la séquence : la cadence l'est en moyenne sur chaque suite sans coupure (un excès noyé dans
    /// une suite plus lente ne se voit pas), le débit dès qu'une seconde entière a pu être mesurée.
    /// Des images lues avant la 1re séquence n'y entrent que si aucune séquence ne s'ouvre.
    #[must_use]
    pub fn unjudged(&self) -> &[Unjudged] {
        self.log.unjudged()
    }

    /// Valeurs mesurées, par séquence : une entrée quand elle finit pour le débit, à
    /// [`Checker::finish`] pour les points d'accès. Mesurées même si aucune règle ne les juge.
    #[must_use]
    pub fn measured(&self) -> &[Measured] {
        self.log.measured()
    }

    /// Entrées de plus de [`MAX_AU_UNITS`] unités : l'appelant le dit, le contrôle est incomplet.
    #[must_use]
    pub fn cut(&self) -> Option<Cut> {
        self.cut
    }
}

/// Ce que compte [`Checker::counts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountKey {
    pub rule: &'static ConfRule,
    /// Rang de la séquence ([`Sequence::index`]).
    pub sequence: u32,
    /// Cause distinguée par la règle : outil, drapeau ou raison ; `""` : une seule.
    pub cause: &'static str,
    /// Image du constat.
    pub decode_idx: u32,
}

/// Règle non jugée dans une séquence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unjudged {
    pub rule: &'static ConfRule,
    /// Rang de la séquence ([`Sequence::index`]).
    pub sequence: u32,
    pub why: Why,
}

/// Pourquoi une règle n'est pas jugée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Why {
    /// Profil ou niveau sans limites connues ici, ou faits de la séquence non lus.
    NoLimits,
    /// Aucune cadence déclarée.
    NoRate,
    /// Aucun temps de décodage, et une cadence déclarée qui n'est pas sûre.
    NoClock,
    /// Images sans temps de décodage parmi d'autres datées : leur instant est inconnu.
    Unplaced,
    /// Moins de 5 s d'affilée pour la cadence, d'une seconde pour le
    /// débit.
    TooShort,
    /// Cadence au-delà de la limite, de trop peu pour l'affirmer.
    Margin,
    /// `vid-output-*` : après une perte, le SPS et le PPS ne sont revenus ni dans le flux, ni par
    /// [`Checker::parameters`], jusqu'à la fin de la séquence.
    SetsLost,
    /// Limites des access units incertaines (SVC, MVC ; pour `vid-sys-aud`, ordre des slices libre aussi).
    Boundaries,
    /// La PMT a changé pendant la séquence : ses descripteurs ne valent pas pour toutes les images.
    PmtChanged,
    /// `vid-sys-descriptor` : la PMT ne porte pas de descripteur de cette vidéo.
    NoDescriptor,
    /// Le descripteur de la PMT décrit une partie des sous-couches temporelles, pas le flux entier.
    SubLayers,
    /// `vid-sys-descriptor` : rien ne dit si le profil du flux entre dans celui du descripteur.
    Undecided,
    /// `vid-dvb-format` : taille hors du tableau des images plein écran, permise si l'image est
    /// affichée plus petite que l'écran, ce que le flux ne dit pas.
    SmallerPicture,
    /// Format que ces règles DVB ne décrivent pas : plus de 60 images par seconde, SVC, MVC, MPEG-1.
    OutOfScope,
    /// `vid-dvb-rap-*` : aucun point d'accès lu.
    NoAccessPoint,
    /// `vid-dvb-rap-indicator` : indicateur inconnu à tous les points d'accès lus.
    NoIndicator,
    /// `vid-dvb-hlg-sei` : transfert 14 sans SEI, du HLG à qui elle manque ou du SDR BT.2020 : ni le
    /// flux ni la PMT ne le disent.
    HlgOrSdr,
    /// `vid-dvb-format` : la PMT annonce que le flux peut contenir des images fixes, dont la cadence
    /// n'est pas imposée.
    StillPictures,
    /// `vid-output-*` : rien à comparer (flux tout IDR, séquence d'une image) ; `vid-level-measured-rate` :
    /// vidéo d'une seule image, sans débit. La règle est sans objet, rien n'a manqué au contrôle.
    NotCompared,
    /// `vid-output-*` : des images étaient à comparer, et n'ont pas pu l'être (PTS tous égaux, image
    /// illisible, rupture de la base de temps).
    Uncomparable,
    /// `vid-sys-descriptor` : le descripteur HEVC ne dit rien du balayage ; ses autres champs sont comparés.
    ScanUnsaid,
    /// De même du transfert.
    TransferUnsaid,
}

impl Why {
    /// Toutes les raisons, dans l'ordre de leur déclaration.
    pub const ALL: [Why; 22] = [
        Why::NoLimits,
        Why::NoRate,
        Why::NoClock,
        Why::Unplaced,
        Why::TooShort,
        Why::Margin,
        Why::SetsLost,
        Why::Boundaries,
        Why::PmtChanged,
        Why::NoDescriptor,
        Why::SubLayers,
        Why::Undecided,
        Why::SmallerPicture,
        Why::OutOfScope,
        Why::NoAccessPoint,
        Why::NoIndicator,
        Why::HlgOrSdr,
        Why::StillPictures,
        Why::NotCompared,
        Why::Uncomparable,
        Why::ScanUnsaid,
        Why::TransferUnsaid,
    ];

    /// Code stable, écrit dans la base de travail.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Why::NoLimits => "no_limits",
            Why::NoRate => "no_rate",
            Why::NoClock => "no_clock",
            Why::Unplaced => "unplaced",
            Why::TooShort => "too_short",
            Why::Margin => "margin",
            Why::SetsLost => "sets_lost",
            Why::Boundaries => "boundaries",
            Why::PmtChanged => "pmt_changed",
            Why::NoDescriptor => "no_descriptor",
            Why::SubLayers => "sub_layers",
            Why::Undecided => "undecided",
            Why::SmallerPicture => "smaller_picture",
            Why::OutOfScope => "out_of_scope",
            Why::NoAccessPoint => "no_access_point",
            Why::NoIndicator => "no_indicator",
            Why::HlgOrSdr => "hlg_or_sdr",
            Why::StillPictures => "still_pictures",
            Why::NotCompared => "not_compared",
            Why::Uncomparable => "uncomparable",
            Why::ScanUnsaid => "scan_unsaid",
            Why::TransferUnsaid => "transfer_unsaid",
        }
    }

    /// Raison de ce code.
    #[must_use]
    pub fn of_code(code: &str) -> Option<Why> {
        Why::ALL.into_iter().find(|w| w.as_str() == code)
    }

    /// Le seul fait sur lequel la règle se tait, faute d'une déclaration à lui comparer : elle y est sans
    /// objet, et juge les autres. `None` : la raison vaut pour toute la règle.
    #[must_use]
    pub fn only_fact(self) -> Option<FactId> {
        match self {
            Why::ScanUnsaid => Some(FactId::Scan),
            Why::TransferUnsaid => Some(FactId::Transfer),
            _ => None,
        }
    }
}

/// Entrées dont des unités n'ont pas été examinées ([`MAX_AU_UNITS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    /// 1re entrée concernée.
    pub decode_idx: u32,
    pub entries: u64,
}
