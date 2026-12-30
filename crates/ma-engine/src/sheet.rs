//! Fiche d'une vidéo (`Engine::video_sequences`, `Engine::video_sheet`) : faits d'une séquence, et
//! verdicts des règles de conformité, lus en base.
//!
//! La fiche ne juge pas (« tout verdict vient d'une règle qui émet aussi un message »), et ne dit
//! « conforme » que de ce qui a été comparé. Pour chaque ligne, dans l'ordre :
//!
//! 1. un message d'erreur ou d'avertissement d'une de ses règles : ce verdict ;
//! 2. une règle qui n'a pas fini : en attente ;
//! 3. valeur absente du flux : non déclarée ;
//! 4. une règle qui n'a pas pu juger ([`UnjudgedRule`]) : sans objet, et la raison ;
//! 5. une règle au moins a comparé la valeur : conforme ; sinon, sans objet.
//!
//! Une règle qui ne compare rien ici (`ma_conform::judges` : codec, conteneur, valeur absente) ne compte
//! pas. Deux raisons n'empêchent pas « conforme » quand une autre règle a jugé : l'absence d'un
//! descripteur facultatif, et les règles DVB coupées, ce qu'elles sont par défaut. Toute autre
//! sous-famille coupée l'empêche, et la ligne le dit.
//!
//! Pendant la passe, une règle des paramètres a fini dès que ses résultats sont en base
//! (`CheckStatus::settled_to`), une règle du flux à la fin de la vidéo. L'état de la passe est lu avant la
//! base : ce qu'il dit fini y est. Si une relance a supprimé ses résultats entre-temps, la fiche attend.

use ma_bits::{UnitTree, Value};
use ma_core::facts::{
    DeclaredRate, Entropy, FactId, FactUnit, HdrNature, HrdRate, PictureCoding, VideoFacts,
};
use ma_core::{Codec, Family, LostWhy, ParamKind, Severity};
use ma_open::{
    CheckState, ConfRule, Enabled, FactsQuality, FrameSyntax, Gap, MediaFile, Needs, RULES,
    RatedFacts, SubFamily, SyntaxAccess, SyntaxError, Why, Wrapping, fact_of_syntax_rule, judges,
    knows_profile,
};
use ma_store::{MeasuredRow, MessageFilter, PidSel, SequenceResults, UnjudgedRow, VerdictRow};

use crate::api::{
    AnalysisWait, ApiError, DoviView, EntropyName, FactName, FactUnitName, FieldTarget,
    HdrNatureName, HrdRateView, InterpView, NotReadyReason, PassState, PictureCodingName, RawField,
    RequestField, RuleFamilyName, RuleFamilyState, SeqInfoView, SheetFacts, SheetRow, SheetTheme,
    SheetValue, UnjudgedReason, UnjudgedRule, VbvView, Verdict, VideoCheck, VideoSequenceView,
    VideoSequences, VideoSheet,
};
use crate::{convert, syntax};

/// Champs codés d'une ligne au plus.
const MAX_RAW: usize = 8;

const PROFILE_TOOL: &str = "vid-profile-tool";
const PROFILE_CONSTRAINT: &str = "vid-profile-constraint";

/// Séquences de la vidéo.
pub(crate) fn sequences(
    acc: &SyntaxAccess,
    video: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<VideoSequences, ApiError> {
    let all = acc.sequences(cancel).map_err(|e| failed(&e, video))?;
    Ok(VideoSequences {
        video,
        sequences: (all.list.iter())
            .map(|s| VideoSequenceView {
                index: s.index,
                first: s.first,
                last: s.last,
            })
            .collect(),
        truncated: all.truncated,
    })
}

fn failed(e: &SyntaxError, video: u32) -> ApiError {
    match e {
        SyntaxError::UnknownFrame => ApiError::InvalidRequest {
            field: RequestField::Sequence,
        },
        e => convert::syntax_error(e, video, 0),
    }
}

/// Contrôle de la vidéo tel que la session le voit, relevé sur le fil appelant, avant la base.
#[derive(Debug, Clone)]
pub(crate) struct Pass {
    /// Analyse dont les résultats se lisent ; `None` : aucune, ou pas commencée.
    pub run: Option<u32>,
    pub state: State,
    /// Règles jugées par cette analyse, sinon celles que jugerait la prochaine ; `None` : aucune.
    pub enabled: Option<Enabled>,
    /// Images dont les résultats sont lisibles.
    pub settled_to: u32,
    pub wait: Option<AnalysisWait>,
    /// Ce que le contrôle fini n'a pas pu juger, dans toute la vidéo.
    pub gaps: Option<Vec<Gap>>,
}

impl Pass {
    fn unjudged(&self) -> Option<Vec<UnjudgedRule>> {
        let of = |g: &Gap| {
            let why = reason(g.why);
            UnjudgedRule {
                rule: g.rule.map(str::to_owned),
                why,
                partial: g.rule.is_some() && of_lost_pictures(why),
            }
        };
        let gaps = self.gaps.as_ref().filter(|_| self.state == State::Done)?;
        Some(gaps.iter().map(of).collect())
    }

    /// Sans la fiche ; `frames` : images de la vidéo.
    pub fn check(&self, video: u32, frames: u32) -> VideoCheck {
        VideoCheck {
            video,
            pass: self.state.view(frames),
            wait: self.wait,
            unjudged: self.unjudged(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Off,
    Waiting,
    Running { done_to: u32 },
    Cancelled { done_to: u32 },
    Failed { done_to: u32 },
    Done,
}

impl State {
    /// `failed` : la passe s'est arrêtée sur une erreur, pas sur une demande.
    pub fn of(s: CheckState, failed: bool) -> State {
        match s {
            CheckState::Waiting => State::Waiting,
            CheckState::Running { done_to } => State::Running { done_to },
            CheckState::Done => State::Done,
            CheckState::Stopped { done_to } if failed => State::Failed { done_to },
            CheckState::Stopped { done_to } => State::Cancelled { done_to },
        }
    }

    fn view(self, frames: u32) -> PassState {
        // Jamais 100 % avant la fin.
        let percent = |done: u32| {
            let p = u64::from(done) * 100 / u64::from(frames.max(1));
            u8::try_from(p.min(99)).unwrap_or(99)
        };
        match self {
            State::Off => PassState::Off,
            State::Waiting => PassState::Waiting,
            State::Running { done_to } => PassState::Running {
                percent: percent(done_to),
            },
            State::Cancelled { done_to } => PassState::Cancelled {
                percent: percent(done_to),
            },
            State::Failed { done_to } => PassState::Failed {
                percent: percent(done_to),
            },
            State::Done => PassState::Done,
        }
    }
}

/// Fiche de la séquence `sequence` de la vidéo `video`.
pub(crate) fn sheet(
    media: &dyn MediaFile,
    acc: &SyntaxAccess,
    (video, sequence): (u32, u32),
    pass: &Pass,
    cancel: &dyn Fn() -> bool,
) -> Result<VideoSheet, ApiError> {
    let store = media.store();
    let in_store = |e| convert::store_error(&e);
    // Avant la liste : une indexation finie ici y a déjà tout écrit.
    let ended = media.progress().complete || media.index_end().is_some();
    let all = acc.sequences(cancel).map_err(|e| failed(&e, video))?;
    if all.list.is_empty() && !ended {
        // Rien encore en base : la séquence n'est pas inconnue. L'index fini, elle l'est (flux sans jeu de
        // paramètres) : rien ne serait plus jamais prêt.
        return Err(ApiError::NotReady {
            reason: NotReadyReason::NotCommitted,
        });
    }
    let read = acc
        .rated_facts(sequence, cancel)
        .map_err(|e| failed(&e, video))?;
    let first = all.list.get(sequence as usize).map_or(0, |s| s.first);
    // Avant les résultats : s'ils sont encore là ensuite, ces comptes sont ceux de la même analyse.
    let (errors, warnings) = counts(media, video)?;
    let (mut pass, mut found) = (pass.clone(), SequenceResults::default());
    if let Some(run) = pass.run {
        let read = store.sequence_results(run, video, sequence);
        if let Some(r) = read.map_err(in_store)? {
            found = r;
        } else {
            // Relancée depuis le relevé : rien de la nouvelle n'est encore connu ici.
            pass.run = None;
            pass.state = State::Waiting;
            pass.settled_to = 0;
        }
    }
    let mut out = VideoSheet {
        video,
        sequence,
        codec: convert::codec(acc.codec_at(first)),
        pass: pass.state.view(store.committed_frames(video)),
        wait: pass.wait,
        rules: (pass.run.and(pass.enabled))
            .map(|e| rules(e, acc.codec_at(first), media.ts_structure().is_some())),
        facts: SheetFacts::Unread,
        errors,
        warnings,
        unjudged: pass.unjudged(),
        rows: Vec::new(),
    };
    let Some(read) = read else {
        return Ok(out);
    };
    // Ses champs codés : en leur absence (image illisible entre-temps), la fiche se passe d'eux.
    let frame = match acc.frame(read.decode_idx, cancel) {
        Ok(f) => Some(f),
        Err(e @ (SyntaxError::Cancelled | SyntaxError::Store(_))) => return Err(failed(&e, video)),
        Err(_) => None,
    };
    let source = Source {
        read: &read,
        frame: frame.as_ref(),
    };
    let judge = Judge {
        facts: &read.facts,
        quality: read.quality,
        wrapping: wrapping(media),
        enabled: pass.enabled,
        done: pass.state == State::Done,
        // Hors d'une image sûre, ce qui a manqué à la passe n'est dit qu'à la fin.
        settled: pass.state == State::Done
            || (first < pass.settled_to && read.quality == FactsQuality::Sure),
        verdicts: &found.verdicts,
        unjudged: &found.unjudged,
        measured: found.measured,
    };
    out.codec = convert::codec(read.facts.codec());
    out.facts = match read.quality {
        FactsQuality::Sure => SheetFacts::Sure,
        FactsQuality::Partial => SheetFacts::Partial,
        FactsQuality::Doubtful => SheetFacts::Doubtful,
    };
    out.rows = (FactId::ALL.into_iter())
        .filter(|&f| exists(f, read.facts.codec(), judge.wrapping == Wrapping::Ts))
        .map(|f| judge.row(f, &source))
        .collect();
    out.rows.sort_by_key(|r| r.theme);
    Ok(out)
}

/// Sous-familles qui valent pour ce contenu, jugées ou coupées selon `enabled`. En MPEG-2, ni HDR ni
/// Systèmes (AUD et descripteur) n'ont de règle.
fn rules(enabled: Enabled, codec: Codec, ts: bool) -> Vec<RuleFamilyState> {
    (SubFamily::ALL.into_iter())
        .filter(|s| match s {
            SubFamily::Systems => ts && codec != Codec::Mpeg2,
            SubFamily::Dvb => ts,
            SubFamily::Hdr => codec != Codec::Mpeg2,
            _ => true,
        })
        .map(|s| RuleFamilyState {
            family: match s {
                SubFamily::Order => RuleFamilyName::Order,
                SubFamily::Profile => RuleFamilyName::Profile,
                SubFamily::Level => RuleFamilyName::Level,
                SubFamily::Output => RuleFamilyName::Output,
                SubFamily::Systems => RuleFamilyName::Systems,
                SubFamily::Dvb => RuleFamilyName::Dvb,
                SubFamily::Hdr => RuleFamilyName::Hdr,
            },
            on: enabled.has(s),
        })
        .collect()
}

fn wrapping(media: &dyn MediaFile) -> Wrapping {
    if media.ts_structure().is_some() {
        Wrapping::Ts
    } else if media.bmff().is_some() {
        Wrapping::Other
    } else {
        Wrapping::Raw
    }
}

/// Erreurs et avertissements de conformité de la vidéo : ceux du rapport filtré sur elle.
fn counts(media: &dyn MediaFile, video: u32) -> Result<(u64, u64), ApiError> {
    let filter = MessageFilter {
        families: vec![Family::Video],
        sub_families: (SubFamily::ALL.iter().map(|s| s.as_str().to_owned())).collect(),
        ..MessageFilter::default()
    };
    let store = media.store();
    let in_store = |e| convert::store_error(&e);
    if media.ts_structure().is_some() {
        let pid = u16::try_from(video).ok();
        let filter = MessageFilter {
            pids: pid.map(PidSel::Pid).into_iter().collect(),
            ..filter
        };
        let all = store.message_counts_by_node(&filter).map_err(in_store)?;
        let own = || all.iter().filter(|c| c.pid == pid);
        Ok((
            own().map(|c| c.errors).sum(),
            own().map(|c| c.warnings).sum(),
        ))
    } else if media.bmff().is_some() {
        let all = store.message_counts_by_track(&filter).map_err(in_store)?;
        let own = all.iter().find(|c| c.track == video);
        Ok(own.map_or((0, 0), |c| (c.errors, c.warnings)))
    } else {
        let all = store.message_counts(&filter).map_err(in_store)?;
        Ok((all.errors, all.warnings))
    }
}

/// Le fait existe-t-il pour ce codec, dans ce conteneur ? Une ligne qui ne pourrait jamais être déclarée
/// n'est pas montrée.
fn exists(fact: FactId, codec: Codec, ts: bool) -> bool {
    match fact {
        FactId::Entropy => codec == Codec::H264,
        FactId::Tiles => codec == Codec::Hevc,
        FactId::RandomAccess => ts,
        FactId::References
        | FactId::Range
        | FactId::ChromaLoc
        | FactId::Mastering
        | FactId::ContentLight
        | FactId::DynamicHdr
        | FactId::Delimiters => codec != Codec::Mpeg2,
        _ => true,
    }
}

fn theme(fact: FactId) -> SheetTheme {
    match fact {
        FactId::Size | FactId::Scan | FactId::Aspect | FactId::Crop => SheetTheme::Image,
        FactId::FrameRate | FactId::PicStruct | FactId::OutputOrder => SheetTheme::Rate,
        FactId::Profile
        | FactId::Level
        | FactId::Chroma
        | FactId::BitDepth
        | FactId::Entropy
        | FactId::References
        | FactId::Tiles => SheetTheme::Coding,
        FactId::Primaries
        | FactId::Transfer
        | FactId::Matrix
        | FactId::Range
        | FactId::ChromaLoc => SheetTheme::Colour,
        FactId::HdrNature | FactId::Mastering | FactId::ContentLight | FactId::DynamicHdr => {
            SheetTheme::Hdr
        }
        FactId::RapInterval | FactId::RandomAccess | FactId::Delimiters => SheetTheme::Access,
        FactId::Bitrate => SheetTheme::Bitrate,
    }
}

fn name(fact: FactId) -> FactName {
    match fact {
        FactId::Size => FactName::Size,
        FactId::Scan => FactName::Scan,
        FactId::Aspect => FactName::Aspect,
        FactId::Crop => FactName::Crop,
        FactId::FrameRate => FactName::FrameRate,
        FactId::PicStruct => FactName::PicStruct,
        FactId::OutputOrder => FactName::OutputOrder,
        FactId::Profile => FactName::Profile,
        FactId::Level => FactName::Level,
        FactId::Chroma => FactName::Chroma,
        FactId::BitDepth => FactName::BitDepth,
        FactId::Entropy => FactName::Entropy,
        FactId::References => FactName::References,
        FactId::Tiles => FactName::Tiles,
        FactId::Primaries => FactName::Primaries,
        FactId::Transfer => FactName::Transfer,
        FactId::Matrix => FactName::Matrix,
        FactId::Range => FactName::Range,
        FactId::ChromaLoc => FactName::ChromaLoc,
        FactId::HdrNature => FactName::HdrNature,
        FactId::Mastering => FactName::Mastering,
        FactId::ContentLight => FactName::ContentLight,
        FactId::DynamicHdr => FactName::DynamicHdr,
        FactId::RapInterval => FactName::RapInterval,
        FactId::RandomAccess => FactName::RandomAccess,
        FactId::Delimiters => FactName::Delimiters,
        FactId::Bitrate => FactName::Bitrate,
    }
}

// ------------------------------------------------------------------ verdicts

/// Code d'une raison, écrit en base par la passe.
fn reason(code: &str) -> UnjudgedReason {
    use UnjudgedReason as R;
    match code {
        "no_limits" => R::NoLimits,
        "no_rate" => R::NoRate,
        "no_clock" => R::NoClock,
        "unplaced" => R::Unplaced,
        "too_short" => R::TooShort,
        "margin" => R::Margin,
        "sets_lost" => R::SetsLost,
        "boundaries" => R::Boundaries,
        "pmt_changed" => R::PmtChanged,
        "no_descriptor" => R::NoDescriptor,
        "sub_layers" => R::SubLayers,
        "undecided" => R::Undecided,
        "smaller_picture" => R::SmallerPicture,
        "out_of_scope" => R::OutOfScope,
        "no_access_point" => R::NoAccessPoint,
        "no_indicator" => R::NoIndicator,
        "hlg_or_sdr" => R::HlgOrSdr,
        "still_pictures" => R::StillPictures,
        "not_compared" => R::NotCompared,
        "uncomparable" => R::Uncomparable,
        "au_skipped" => R::AuSkipped,
        "au_cut" => R::AuCut,
        "sequences_cut" => R::SequencesCut,
        "no_facts" => R::NoFacts,
        "damaged" => R::Damaged,
        "segment_unreachable" => R::SegmentUnreachable,
        "encrypted" => R::Encrypted,
        "profile_unjudged" => R::ProfileUnjudged,
        "start_lost" => R::StartLost,
        "capture_start" => R::CaptureStart,
        "before_pmt" => R::BeforePmt,
        "near_pmt" => R::NearPmt,
        "before_access" => R::BeforeAccess,
        _ => R::Other,
    }
}

/// Des images de la séquence ont manqué à la règle ; elle a jugé les autres.
fn of_lost_pictures(why: UnjudgedReason) -> bool {
    matches!(
        why,
        UnjudgedReason::Damaged
            | UnjudgedReason::AuSkipped
            | UnjudgedReason::AuCut
            | UnjudgedReason::SegmentUnreachable
            | UnjudgedReason::StartLost
            | UnjudgedReason::BeforePmt
    )
}

/// Cette sous-famille, coupée par défaut, ne retire rien au verdict des autres.
fn opt_in(sub: SubFamily) -> bool {
    sub == SubFamily::Dvb
}

/// Règles de syntaxe des faits, par codec : lues dans le SPS (vrai), déjà lu quand la séquence s'ouvre, ou
/// ailleurs dans le flux. Table de `fact_of_syntax_rule`, qui dit leur fait.
const SYNTAX: [(&str, Codec, bool); 25] = [
    ("syn-hevc-sps-size", Codec::Hevc, true),
    ("syn-mpeg2-seq-size", Codec::Mpeg2, true),
    ("syn-h264-sps-crop", Codec::H264, true),
    ("syn-hevc-sps-conf-win", Codec::Hevc, true),
    ("syn-h264-vui-aspect-ratio", Codec::H264, true),
    ("syn-mpeg2-aspect-ratio", Codec::Mpeg2, true),
    ("syn-h264-vui-timing", Codec::H264, true),
    ("syn-hevc-vui-timing", Codec::Hevc, true),
    ("syn-mpeg2-frame-rate", Codec::Mpeg2, true),
    ("syn-mpeg2-picture-structure", Codec::Mpeg2, false),
    ("syn-h264-sps-poc-type", Codec::H264, true),
    ("syn-h264-sps-poc-lsb-bits", Codec::H264, true),
    ("syn-h264-sps-poc-cycle", Codec::H264, true),
    ("syn-hevc-sps-poc-lsb-bits", Codec::Hevc, true),
    ("syn-h264-sps-reserved-zero", Codec::H264, true),
    ("syn-mpeg2-profile-level", Codec::Mpeg2, true),
    ("syn-h264-sps-chroma-format", Codec::H264, true),
    ("syn-hevc-sps-chroma-format", Codec::Hevc, true),
    ("syn-mpeg2-chroma-format", Codec::Mpeg2, true),
    ("syn-h264-sps-bit-depth", Codec::H264, true),
    ("syn-hevc-sps-bit-depth", Codec::Hevc, true),
    ("syn-h264-sps-ref-frames", Codec::H264, true),
    ("syn-hevc-pps-tiles", Codec::Hevc, false),
    ("syn-h264-hrd-cpb-cnt", Codec::H264, true),
    ("syn-hevc-hrd-cpb-cnt", Codec::Hevc, true),
];

/// Ce que les règles disent d'une ligne.
#[derive(Default)]
struct Said {
    worst: Option<Severity>,
    messages: u64,
    first_message: Option<u64>,
    pending: bool,
    /// Une règle a comparé la valeur, sans réserve.
    judged: bool,
    /// Une raison empêche de dire la ligne conforme.
    blocked: bool,
    unjudged: Vec<UnjudgedRule>,
}

/// Règles et résultats d'une séquence.
struct Judge<'a> {
    facts: &'a VideoFacts,
    quality: FactsQuality,
    wrapping: Wrapping,
    enabled: Option<Enabled>,
    /// Tous les résultats de la vidéo sont en base ; ceux des paramètres de la séquence.
    done: bool,
    settled: bool,
    verdicts: &'a [VerdictRow],
    unjudged: &'a [UnjudgedRow],
    measured: Option<MeasuredRow>,
}

impl Judge<'_> {
    fn row(&self, fact: FactId, source: &Source<'_>) -> SheetRow {
        let raw = source.raw(fact);
        let value = value(self.facts, self.measured.as_ref(), fact, &raw);
        let absent = value == SheetValue::Absent;
        let mut said = self.said(fact);
        // Des métadonnées que des pertes ont pu emporter ne sont pas « non déclarées ».
        let lost = absent
            && self.quality != FactsQuality::Sure
            && matches!(
                fact,
                FactId::HdrNature | FactId::Mastering | FactId::ContentLight | FactId::DynamicHdr
            );
        if lost {
            said.unjudged.push(UnjudgedRule {
                rule: None,
                why: match source.read.start_lost {
                    _ if source.read.damaged => UnjudgedReason::Damaged,
                    Some(LostWhy::BeforePmt) => UnjudgedReason::BeforePmt,
                    Some(_) => UnjudgedReason::StartLost,
                    None => UnjudgedReason::Damaged,
                },
                partial: false,
            });
        }
        // Une mesure absente n'est pas une déclaration absente : elle attend la fin, ou n'a pas pu être
        // faite.
        let measure = fact == FactId::RapInterval;
        let verdict = match said.worst {
            Some(Severity::Error) => Verdict::Error,
            Some(Severity::Warning) => Verdict::Warning,
            _ if said.pending || (absent && measure && !self.done) => Verdict::Pending,
            _ if absent && !lost && !measure => Verdict::NotDeclared,
            _ if absent || said.blocked || !said.judged => Verdict::NotApplicable,
            _ => Verdict::Ok,
        };
        SheetRow {
            theme: theme(fact),
            fact: name(fact),
            value,
            container: (self.facts.source(fact)).is_some_and(|s| s.unit == FactUnit::Container),
            target: source.target(fact),
            raw: raw.into_iter().map(|r| r.0).collect(),
            verdict,
            messages: said.messages,
            first_message: said.first_message,
            unjudged: said.unjudged,
        }
    }

    fn said(&self, fact: FactId) -> Said {
        let mut said = Said::default();
        for v in self.verdicts.iter().filter(|v| concerns(v, fact)) {
            said.worst = match (said.worst, v.severity) {
                (Some(Severity::Error), _) | (_, Severity::Error) => Some(Severity::Error),
                (Some(Severity::Warning), _) | (_, Severity::Warning) => Some(Severity::Warning),
                _ => Some(Severity::Info),
            };
            said.messages += v.messages;
            said.first_message = match (said.first_message, v.first_message) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        for r in RULES.iter().filter(|r| r.facts.contains(&fact)) {
            self.rule(r, fact, &mut said);
        }
        for (id, codec, sps) in SYNTAX {
            // Sans son champ dans le flux, elle n'a rien lu ; la cadence d'un VPS n'est pas celle qu'elle juge.
            let source = self.facts.source(fact).map(|s| s.unit);
            let read = match source {
                None | Some(FactUnit::Container) => false,
                Some(FactUnit::Vps) => fact != FactId::FrameRate,
                Some(_) => true,
            };
            if read && codec == self.facts.codec() && fact_of_syntax_rule(id) == Some(fact) {
                self.syntax(id, sps, &mut said);
            }
        }
        if said.judged {
            // Les règles DVB coupées ne s'expliquent que si elles manquent au verdict.
            let of = |u: &UnjudgedRule| RULES.iter().find(|r| u.rule.as_deref() == Some(r.def.id));
            said.unjudged.retain(|u| {
                u.why != UnjudgedReason::Disabled || !of(u).is_some_and(|r| opt_in(r.sub))
            });
        }
        said
    }

    fn rule(&self, r: &ConfRule, fact: FactId, said: &mut Said) {
        // Un profil inconnu : ses outils et ses contraintes ne sont pas jugés, et le message
        // `vid-profile-unjudged` le dit.
        let unknown = matches!(r.def.id, PROFILE_TOOL | PROFILE_CONSTRAINT)
            && self.facts.profile.is_some()
            && !knows_profile(self.facts);
        if !unknown && !judges(r, fact, self.facts, self.wrapping) {
            return;
        }
        let mut push = |why, partial, blocks| {
            said.blocked |= blocks;
            said.unjudged.push(UnjudgedRule {
                rule: Some(r.def.id.to_owned()),
                why,
                partial,
            });
        };
        if !self.enabled.is_some_and(|e| e.has(r.sub)) {
            return push(UnjudgedReason::Disabled, false, !opt_in(r.sub));
        }
        if !(self.done || (r.needs == Needs::Params && self.settled)) {
            said.pending = true;
            return;
        }
        if unknown {
            return push(UnjudgedReason::ProfileUnjudged, false, true);
        }
        let of_rule = |u: &&UnjudgedRow| u.rule == r.def.id;
        let silent = |u: &UnjudgedRow| Why::of_code(&u.why).and_then(Why::only_fact);
        if (self.unjudged.iter().filter(of_rule)).any(|u| silent(u) == Some(fact)) {
            // Rien à comparer à ce fait : la règle y est sans objet.
            return;
        }
        let mut whys = (self.unjudged.iter().filter(of_rule)).filter(|u| silent(u).is_none());
        if let Some(u) = whys.next() {
            for u in std::iter::once(u).chain(whys) {
                let why = reason(&u.why);
                let partial = of_lost_pictures(why) && self.quality != FactsQuality::Doubtful;
                push(why, partial, why != UnjudgedReason::NoDescriptor);
            }
            return;
        }
        said.judged = true;
    }

    /// Règle de syntaxe `id`. La syntaxe est toujours lue ; ses fautes n'ont de verdict qu'avec la
    /// conformité, et jamais dans une image perdue.
    fn syntax(&self, id: &str, sps: bool, said: &mut Said) {
        let mut push = |why, partial| {
            said.blocked = true;
            said.unjudged.push(UnjudgedRule {
                rule: Some(id.to_owned()),
                why,
                partial,
            });
        };
        if self.enabled.is_none() {
            return push(UnjudgedReason::Disabled, false);
        }
        if !(self.done || (sps && self.settled)) {
            said.pending = true;
            return;
        }
        if self.quality == FactsQuality::Doubtful {
            return push(UnjudgedReason::Damaged, false);
        }
        // Les raisons de la passe valent pour toutes les règles du flux.
        let lost = (self.unjudged.iter().map(|u| reason(&u.why)))
            .find(|&w| of_lost_pictures(w) || of_whole_sequence(w));
        match lost {
            Some(why) if of_whole_sequence(why) => push(why, false),
            Some(why) if !sps => push(why, true),
            // Les faits ne viennent pas d'une image sûre : la passe n'a peut-être jamais lu ce SPS.
            Some(why) if self.quality != FactsQuality::Sure => push(why, false),
            _ => said.judged = true,
        }
    }
}

/// Aucune image de la séquence n'a été jugée.
fn of_whole_sequence(why: UnjudgedReason) -> bool {
    matches!(
        why,
        UnjudgedReason::NoFacts | UnjudgedReason::SequencesCut | UnjudgedReason::Encrypted
    )
}

/// Le constat `v` se montre-t-il sur la ligne `fact` ? Sur celle du fait qu'il cite ; une limite du niveau
/// dépassée, sur celle du niveau aussi, et un outil hors du profil, sur celle du profil.
fn concerns(v: &VerdictRow, fact: FactId) -> bool {
    v.fact == Some(fact)
        || (fact == FactId::Level && v.rule.starts_with("vid-level-"))
        || (fact == FactId::Profile && v.rule == PROFILE_TOOL)
}

// ------------------------------------------------------------------ valeurs

fn value(
    f: &VideoFacts,
    measured: Option<&MeasuredRow>,
    fact: FactId,
    raw: &[(RawField, Option<InterpView>)],
) -> SheetValue {
    let seq = convert::seq_info(&f.seq);
    let colour = |code: Option<u8>, preferred| match code {
        None => SheetValue::Absent,
        Some(code) => SheetValue::Colour {
            code,
            name: raw.first().and_then(|r| r.1.clone()),
            preferred,
        },
    };
    match fact {
        FactId::Size | FactId::Scan | FactId::Aspect | FactId::Crop => image(f, &seq, fact),
        FactId::FrameRate => seq.frame_rate.map_or(SheetValue::Absent, |rate| {
            let other = f.picture_rate.filter(|r| Some(*r) != f.seq.frame_rate);
            SheetValue::FrameRate {
                rate,
                picture_rate: other.map(convert::ratio),
                fixed: f.fixed_rate,
            }
        }),
        FactId::PicStruct => f
            .pic_struct
            .map_or(SheetValue::Absent, |value| SheetValue::PicStruct { value }),
        FactId::OutputOrder => {
            let o = &f.output;
            if o.poc_type.is_none() && o.max_reorder.is_none() && o.low_delay.is_none() {
                SheetValue::Absent
            } else {
                SheetValue::OutputOrder {
                    poc_type: o.poc_type,
                    max_reorder: o.max_reorder,
                    max_latency_plus1: o.max_latency_plus1,
                    low_delay: o.low_delay,
                }
            }
        }
        FactId::Profile
        | FactId::Level
        | FactId::Chroma
        | FactId::BitDepth
        | FactId::Entropy
        | FactId::References
        | FactId::Tiles => coding(f, seq, fact),
        FactId::Primaries => colour(f.primaries, None),
        FactId::Transfer => colour(f.transfer, f.alternative_transfer),
        FactId::Matrix => colour(f.matrix, None),
        FactId::Range => f
            .full_range
            .map_or(SheetValue::Absent, |full| SheetValue::Range { full }),
        FactId::ChromaLoc => {
            f.chroma_loc
                .map_or(SheetValue::Absent, |(top, bottom)| SheetValue::ChromaLoc {
                    top,
                    bottom,
                })
        }
        FactId::HdrNature | FactId::Mastering | FactId::ContentLight | FactId::DynamicHdr => {
            hdr(f, fact)
        }
        FactId::RapInterval => match measured {
            Some(&MeasuredRow {
                rap_max: Some(max),
                rap_mean: mean,
                ..
            }) => SheetValue::RapInterval { max, mean },
            _ => SheetValue::Absent,
        },
        FactId::RandomAccess => f
            .random_access
            .map_or(SheetValue::Absent, |flag| SheetValue::RandomAccess { flag }),
        FactId::Delimiters => {
            f.delimiters
                .map_or(SheetValue::Absent, |present| SheetValue::Delimiters {
                    present,
                })
        }
        FactId::Bitrate => bitrate(f, measured.and_then(|m| m.max_bps)),
    }
}

fn image(f: &VideoFacts, seq: &SeqInfoView, fact: FactId) -> SheetValue {
    match fact {
        FactId::Size => SheetValue::Size {
            width: f.seq.width,
            height: f.seq.height,
            coded_width: f.seq.coded_width,
            coded_height: f.seq.coded_height,
            one_field: f.coding == PictureCoding::Fields,
        },
        FactId::Scan => SheetValue::Scan {
            scan: seq.scan,
            coding: match f.coding {
                PictureCoding::Frames => PictureCodingName::Frames,
                PictureCoding::FramesOrFields => PictureCodingName::FramesOrFields,
                PictureCoding::Mbaff => PictureCodingName::Mbaff,
                PictureCoding::Fields => PictureCodingName::Fields,
            },
        },
        FactId::Aspect if seq.sar.is_none() && seq.dar.is_none() => SheetValue::Absent,
        FactId::Aspect => SheetValue::Aspect {
            sar: seq.sar,
            dar: seq.dar,
        },
        FactId::Crop if f.codec() == Codec::Mpeg2 && f.display_size.is_none() => SheetValue::Absent,
        _ => {
            let [left, right, top, bottom] = f.crop;
            SheetValue::Crop {
                left,
                right,
                top,
                bottom,
                display_width: f.display_size.map(|s| s.0.into()),
                display_height: f.display_size.map(|s| s.1.into()),
            }
        }
    }
}

fn coding(f: &VideoFacts, seq: SeqInfoView, fact: FactId) -> SheetValue {
    match fact {
        FactId::Profile => f
            .profile
            .map_or(SheetValue::Absent, |p| SheetValue::Profile {
                name: seq.profile,
                idc: p.idc,
            }),
        FactId::Level => f.level.map_or(SheetValue::Absent, |l| SheetValue::Level {
            name: seq.level,
            tier: seq.tier,
            idc: l.idc,
        }),
        FactId::Chroma => SheetValue::Chroma { chroma: seq.chroma },
        FactId::BitDepth => SheetValue::BitDepth {
            luma: f.seq.bit_depth_luma,
            chroma: f.seq.bit_depth_chroma,
        },
        FactId::Entropy => f
            .entropy
            .map_or(SheetValue::Absent, |e| SheetValue::Entropy {
                mode: match e {
                    Entropy::Cavlc => EntropyName::Cavlc,
                    Entropy::Cabac => EntropyName::Cabac,
                    Entropy::Vlc => EntropyName::Vlc,
                },
                transform_8x8: f.transform_8x8,
            }),
        FactId::References => {
            let r = f.references;
            if r.max_ref_frames.is_none() && r.dpb.is_none() {
                SheetValue::Absent
            } else {
                SheetValue::References {
                    max_ref_frames: r.max_ref_frames,
                    dpb: r.dpb,
                }
            }
        }
        _ => f.tiles.map_or(SheetValue::Absent, |t| SheetValue::Tiles {
            columns: t.columns,
            rows: t.rows,
            wavefront: t.wavefront,
            ctb_size: f.seq.ctb_size,
        }),
    }
}

fn hdr(f: &VideoFacts, fact: FactId) -> SheetValue {
    let dynamic = &f.dynamic_hdr;
    match fact {
        FactId::HdrNature => f.hdr.map_or(SheetValue::Absent, |h| SheetValue::Hdr {
            nature: match h {
                HdrNature::Sdr => HdrNatureName::Sdr,
                HdrNature::Pq => HdrNatureName::Pq,
                HdrNature::Hdr10 => HdrNatureName::Hdr10,
                HdrNature::Hdr10Plus => HdrNatureName::Hdr10Plus,
                HdrNature::Hlg => HdrNatureName::Hlg,
                HdrNature::DolbyVision { .. } => HdrNatureName::DolbyVision,
            },
            dovi_profile: match h {
                HdrNature::DolbyVision { profile } => profile,
                _ => None,
            },
        }),
        FactId::Mastering => f.mastering.map_or(SheetValue::Absent, |m| {
            let points = m.primaries.iter().chain([&m.white]);
            SheetValue::Mastering {
                primaries: points.map(|p| [p.0, p.1]).collect(),
                max_luminance: m.known_max_luminance(),
                min_luminance: Some(m.min_luminance).filter(|l| (1..=50_000).contains(l)),
            }
        }),
        FactId::ContentLight => {
            f.content_light
                .map_or(SheetValue::Absent, |c| SheetValue::ContentLight {
                    max_cll: Some(c.max_cll).filter(|&l| l != 0),
                    max_fall: Some(c.max_fall).filter(|&l| l != 0),
                })
        }
        _ if !dynamic.hdr10plus && !dynamic.dolby_vision && dynamic.dovi.is_none() => {
            SheetValue::Absent
        }
        _ => SheetValue::DynamicHdr {
            hdr10plus: dynamic.hdr10plus,
            dolby_vision: dynamic.dolby_vision,
            dovi: dynamic.dovi.map(|d| DoviView {
                profile: d.profile,
                level: d.level,
                compatibility: d.compatibility,
            }),
        },
    }
}

fn bitrate(f: &VideoFacts, measured_max: Option<u64>) -> SheetValue {
    let rates = |all: &[HrdRate]| {
        all.iter()
            .map(|r| HrdRateView {
                bit_rate: r.bit_rate,
                cpb_size: r.cpb_size,
                cbr: r.cbr,
            })
            .collect()
    };
    let (nal, vcl, vbv) = match &f.bit_rate {
        None if measured_max.is_none() => return SheetValue::Absent,
        None => (Vec::new(), Vec::new(), None),
        Some(DeclaredRate::Hrd { nal, vcl }) => (rates(nal), rates(vcl), None),
        Some(DeclaredRate::Vbv { bit_rate, buffer }) => {
            let (bit_rate, buffer) = (*bit_rate, *buffer);
            (Vec::new(), Vec::new(), Some(VbvView { bit_rate, buffer }))
        }
    };
    SheetValue::Bitrate {
        nal,
        vcl,
        vbv,
        measured_max,
    }
}

// ------------------------------------------------------------------ champs codés

/// Faits et syntaxe de l'image d'où ils viennent.
struct Source<'a> {
    read: &'a RatedFacts,
    frame: Option<&'a FrameSyntax>,
}

impl Source<'_> {
    /// Champs codés du fait, celui de sa source d'abord, et leur interprétation. Vide si la source n'est pas
    /// dans le flux.
    fn raw(&self, fact: FactId) -> Vec<(RawField, Option<InterpView>)> {
        let Some(source) = self.read.facts.source(fact) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for field in std::iter::once(&source.field).chain(related(fact)) {
            if out.iter().any(|r: &(RawField, _)| r.0.name == *field) {
                continue;
            }
            self.find(source.unit, field, &mut out);
        }
        out.truncate(MAX_RAW);
        out
    }

    /// Ajoute les champs `field` de l'unité `unit` ; rend l'identifiant de son jeu.
    fn find(
        &self,
        unit: FactUnit,
        field: &str,
        out: &mut Vec<(RawField, Option<InterpView>)>,
    ) -> Option<u8> {
        let frame = self.frame?;
        let mut read = |tree: &UnitTree| {
            let mut found = false;
            for n in tree.nodes.iter().filter(|n| n.name == field) {
                let Some(value) = n.value.filter(|v| *v != Value::Opaque) else {
                    continue;
                };
                found = true;
                if out.len() < MAX_RAW {
                    let raw = RawField {
                        name: field.to_owned(),
                        idx: n.idx.as_slice().to_vec(),
                        value: syntax::value(value),
                    };
                    out.push((raw, n.interp.map(convert::interp)));
                }
            }
            found
        };
        if let Some(kind) = param_kind(unit) {
            let set = frame.syntax.active.iter().find(|a| a.kind == kind)?;
            let found = set.trees.iter().filter(|t| read(t)).count() > 0;
            return found.then_some(set.id);
        }
        let of = match unit {
            FactUnit::Sei(n) => u8::try_from(n).ok()?,
            FactUnit::PictureExtension => 0,
            _ => return None,
        };
        // Le 1er message ou la 1re extension de l'image, comme les faits.
        let mut units = frame.syntax.units.iter();
        units.any(|u| read(&u.tree)).then_some(of)
    }

    /// Champ à montrer ; `None` s'il n'est pas dans la vue brute (conteneur, valeur déduite).
    fn target(&self, fact: FactId) -> Option<FieldTarget> {
        let source = self.read.facts.source(fact)?;
        let id = self.find(source.unit, source.field, &mut Vec::new())?;
        Some(FieldTarget {
            decode_idx: self.read.decode_idx,
            kind: match source.unit {
                FactUnit::Vps => FactUnitName::Vps,
                FactUnit::Sps => FactUnitName::Sps,
                FactUnit::Pps => FactUnitName::Pps,
                FactUnit::SequenceHeader => FactUnitName::SequenceHeader,
                FactUnit::SequenceExtension => FactUnitName::SequenceExtension,
                FactUnit::SequenceDisplayExtension => FactUnitName::SequenceDisplayExtension,
                FactUnit::PictureExtension => FactUnitName::PictureExtension,
                FactUnit::Sei(_) => FactUnitName::Sei,
                FactUnit::Container => return None,
            },
            id,
            field: source.field.to_owned(),
        })
    }
}

fn param_kind(unit: FactUnit) -> Option<ParamKind> {
    match unit {
        FactUnit::Vps => Some(ParamKind::Vps),
        FactUnit::Sps => Some(ParamKind::Sps),
        FactUnit::Pps => Some(ParamKind::Pps),
        FactUnit::SequenceHeader
        | FactUnit::SequenceExtension
        | FactUnit::SequenceDisplayExtension => Some(ParamKind::Mpeg2Sequence),
        FactUnit::PictureExtension | FactUnit::Sei(_) | FactUnit::Container => None,
    }
}

/// Champs montrés avec celui de la source, tous codecs réunis : ceux d'un autre codec ne sont pas dans
/// l'arbre.
fn related(fact: FactId) -> &'static [&'static str] {
    match fact {
        FactId::Size => &[
            "pic_height_in_map_units_minus1",
            "pic_height_in_luma_samples",
            "vertical_size_value",
        ],
        FactId::Scan => &[
            "mb_adaptive_frame_field_flag",
            "general_interlaced_source_flag",
            "field_seq_flag",
        ],
        FactId::Aspect => &["sar_width", "sar_height"],
        FactId::Crop => &[
            "frame_crop_left_offset",
            "frame_crop_right_offset",
            "frame_crop_top_offset",
            "frame_crop_bottom_offset",
            "conf_win_right_offset",
            "conf_win_top_offset",
            "conf_win_bottom_offset",
            "display_vertical_size",
        ],
        FactId::FrameRate => &[
            "num_units_in_tick",
            "vui_num_units_in_tick",
            "vps_num_units_in_tick",
            "fixed_frame_rate_flag",
            "frame_rate_extension_n",
            "frame_rate_extension_d",
        ],
        FactId::OutputOrder => &["max_num_reorder_frames", "sps_max_latency_increase_plus1"],
        FactId::Profile => &[
            "constraint_set0_flag",
            "constraint_set1_flag",
            "constraint_set2_flag",
            "constraint_set3_flag",
            "constraint_set4_flag",
            "constraint_set5_flag",
        ],
        FactId::Level => &["general_tier_flag"],
        FactId::BitDepth => &["bit_depth_chroma_minus8"],
        FactId::Entropy => &["transform_8x8_mode_flag"],
        FactId::References => &["max_dec_frame_buffering"],
        FactId::Tiles => &["num_tile_rows_minus1", "entropy_coding_sync_enabled_flag"],
        FactId::ChromaLoc => &["chroma_sample_loc_type_bottom_field"],
        FactId::Mastering => &["min_display_mastering_luminance"],
        FactId::ContentLight => &["max_pic_average_light_level"],
        FactId::Bitrate => &[
            "bit_rate_scale",
            "cpb_size_value_minus1",
            "cpb_size_scale",
            "cbr_flag",
            "vbv_buffer_size_value",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use ma_core::facts::{LevelFact, ProfileFact};
    use ma_core::{Chroma, Interp, Ratio, Scan, SeqInfo};
    use ma_trace::covers;

    use super::*;

    /// La fiche compte la conformité seule : timing et buffers, de la même famille, ont leur onglet.
    #[test]
    fn counts_leave_timing_and_buffers_out() {
        let mut all = SubFamily::ALL.iter().map(|s| s.as_str());
        assert!(all.all(|s| s != "timing" && s != "buffer"));
    }

    /// H.264 High 4.0, 1920 × 1080 à 25 images par seconde.
    fn facts() -> VideoFacts {
        let mut f = VideoFacts::new(SeqInfo {
            codec: Codec::H264,
            profile: Interp::Name("High"),
            level: Some(Interp::Name("4")),
            tier: None,
            width: 1_920,
            height: 1_080,
            coded_width: 1_920,
            coded_height: 1_088,
            frame_rate: Some(Ratio { num: 25, den: 1 }),
            scan: Scan::Progressive,
            sar: None,
            dar: None,
            chroma: Chroma::C420,
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            ctb_size: None,
        });
        f.profile = Some(ProfileFact {
            idc: 100,
            ..ProfileFact::default()
        });
        f.level = Some(LevelFact {
            idc: 40,
            high_tier: None,
        });
        for fact in [FactId::Size, FactId::Profile, FactId::Level, FactId::Chroma] {
            f.sources.set(fact, FactUnit::Sps, "champ");
        }
        f
    }

    /// Contrôle fini, règles par défaut, en TS, sans constat ni réserve.
    fn done(facts: &VideoFacts) -> Judge<'_> {
        Judge {
            facts,
            quality: FactsQuality::Sure,
            wrapping: Wrapping::Ts,
            enabled: Some(Enabled::default()),
            done: true,
            settled: true,
            verdicts: &[],
            unjudged: &[],
            measured: None,
        }
    }

    fn row(j: &Judge<'_>, fact: FactId) -> SheetRow {
        let read = RatedFacts {
            facts: j.facts.clone(),
            quality: j.quality,
            decode_idx: 0,
            start_lost: None,
            damaged: false,
        };
        let source = Source {
            read: &read,
            frame: None,
        };
        j.row(fact, &source)
    }

    fn found(rule: &str, fact: FactId, severity: Severity) -> VerdictRow {
        VerdictRow {
            seq: 0,
            fact: Some(fact),
            rule: rule.to_owned(),
            severity,
            count: 3,
            messages: 1,
            first_message: Some(7),
        }
    }

    fn because(rule: &str, why: &str) -> UnjudgedRow {
        UnjudgedRow {
            seq: 0,
            rule: rule.to_owned(),
            why: why.to_owned(),
        }
    }

    fn whys(r: &SheetRow) -> Vec<(&str, UnjudgedReason, bool)> {
        let rule = |u: &UnjudgedRule| -> &str { u.rule.as_deref().map_or("", |s| leak(s)) };
        r.unjudged
            .iter()
            .map(|u| (rule(u), u.why, u.partial))
            .collect()
    }

    fn leak(s: &str) -> &'static str {
        Box::leak(s.to_owned().into_boxed_str())
    }

    /// Les six verdicts ; un réglage coupé et une passe annulée ne disent jamais « conforme ».
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn verdict_table() {
        let f = facts();
        let verdict = |j: &Judge<'_>, fact| row(j, fact).verdict;
        assert_eq!(verdict(&done(&f), FactId::Size), Verdict::Ok);

        for (severity, want) in [
            (Severity::Error, Verdict::Error),
            (Severity::Warning, Verdict::Warning),
            // Une information ne reproche rien.
            (Severity::Info, Verdict::Ok),
        ] {
            let verdicts = [found("vid-level-size", FactId::Size, severity)];
            let j = Judge {
                verdicts: &verdicts,
                ..done(&f)
            };
            for fact in [FactId::Size, FactId::Level] {
                let r = row(&j, fact);
                assert_eq!((r.verdict, r.messages), (want, 1), "{fact:?} {severity:?}");
                assert_eq!(r.first_message, Some(7));
            }
            assert_eq!(row(&j, FactId::Chroma).messages, 0);
        }

        // Paramètres lus, flux en cours ou passe annulée : seul ce que jugent les paramètres est dit.
        let part = Judge {
            done: false,
            ..done(&f)
        };
        assert_eq!(verdict(&part, FactId::Size), Verdict::Ok);
        for fact in [FactId::Level, FactId::Chroma, FactId::FrameRate] {
            assert_eq!(verdict(&part, fact), Verdict::Pending, "{fact:?}");
        }
        // Rien de lu.
        let none = Judge {
            settled: false,
            ..part
        };
        for fact in FactId::ALL {
            let v = verdict(&none, fact);
            assert_ne!(v, Verdict::Ok, "{fact:?}");
        }
        // Une faute déjà trouvée n'attend pas.
        let verdicts = [found("vid-level-rate", FactId::FrameRate, Severity::Error)];
        let j = Judge {
            done: false,
            verdicts: &verdicts,
            ..done(&f)
        };
        assert_eq!(verdict(&j, FactId::FrameRate), Verdict::Error);

        assert_eq!(verdict(&done(&f), FactId::Primaries), Verdict::NotDeclared);

        // Sous-famille coupée.
        let off = Judge {
            enabled: Some(Enabled::default().with(SubFamily::Level, false)),
            ..done(&f)
        };
        let r = row(&off, FactId::Size);
        assert_eq!(r.verdict, Verdict::NotApplicable);
        let (off, whole) = (UnjudgedReason::Disabled, false);
        assert!(whys(&r).contains(&("vid-level-size", off, whole)));
        // Toutes : même un fait que seule la syntaxe juge n'est pas dit conforme.
        let mut f = f;
        for fact in FactId::ALL {
            f.sources.set(fact, FactUnit::Sps, "champ");
        }
        assert_eq!(row(&done(&f), FactId::Crop).verdict, Verdict::Ok);
        let j = Judge {
            enabled: None,
            ..done(&f)
        };
        for fact in FactId::ALL {
            assert_ne!(row(&j, fact).verdict, Verdict::Ok, "{fact:?}");
        }
    }

    /// Passe arrêtée : annulée ou en échec ; jamais 100 % avant la fin.
    #[covers("VCONF.RUN.01")]
    #[test]
    fn a_stopped_pass_says_how() {
        let stopped = CheckState::Stopped { done_to: 50 };
        for (failed, want) in [
            (true, PassState::Failed { percent: 50 }),
            (false, PassState::Cancelled { percent: 50 }),
        ] {
            assert_eq!(State::of(stopped, failed).view(100), want);
        }
        let end = State::of(CheckState::Running { done_to: 100 }, false);
        assert_eq!(end.view(100), PassState::Running { percent: 99 });
        assert_eq!(end.view(0), PassState::Running { percent: 99 });
    }

    /// DVB coupé, ou hors d'un TS : ce que DVB seul juge est sans objet ; le reste garde son verdict.
    #[covers("SHEET.VERDICT.01", "VCONF.DVB.01")]
    #[test]
    fn dvb_is_never_vouched_for_when_off() {
        let mut f = facts();
        f.chroma_loc = Some((0, 0));
        let r = row(&done(&f), FactId::ChromaLoc);
        assert_eq!(r.verdict, Verdict::NotApplicable);
        let off = UnjudgedReason::Disabled;
        assert_eq!(whys(&r), [("vid-dvb-chroma-loc", off, false)]);
        let on = Some(Enabled::default().with(SubFamily::Dvb, true));
        let j = Judge {
            enabled: on,
            ..done(&f)
        };
        assert_eq!(row(&j, FactId::ChromaLoc).verdict, Verdict::Ok);
        let j = Judge {
            wrapping: Wrapping::Other,
            ..j
        };
        let r = row(&j, FactId::ChromaLoc);
        assert_eq!((r.verdict, r.unjudged), (Verdict::NotApplicable, vec![]));
        assert_eq!(row(&j, FactId::Size).verdict, Verdict::Ok);
    }

    /// Une valeur lue dans le conteneur le dit : elle ne vient pas du flux.
    #[covers("SHEET.FACT.02")]
    #[test]
    fn a_value_of_the_container_says_so() {
        let mut f = facts();
        assert!(!row(&done(&f), FactId::Size).container);
        f.sources
            .set(FactId::DynamicHdr, FactUnit::Container, "dv_profile");
        assert!(row(&done(&f), FactId::DynamicHdr).container);
    }

    /// Une règle non jugée n'est jamais « conforme », et la ligne dit pourquoi.
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn an_unjudged_rule_is_never_ok() {
        let f = facts();
        for why in Why::ALL.into_iter().filter(|w| w.only_fact().is_none()) {
            assert_ne!(reason(why.as_str()), UnjudgedReason::Other, "{why:?}");
        }
        for code in [
            "au_skipped",
            "au_cut",
            "sequences_cut",
            "no_facts",
            "damaged",
            "segment_unreachable",
            "encrypted",
            "start_lost",
            "capture_start",
            "before_pmt",
            "near_pmt",
            "before_access",
        ] {
            assert_ne!(reason(code), UnjudgedReason::Other, "{code}");
        }
        let judged = |rows: &[UnjudgedRow], quality, fact| {
            row(
                &Judge {
                    unjudged: rows,
                    quality,
                    ..done(&f)
                },
                fact,
            )
        };
        let sure = FactsQuality::Sure;
        let r = judged(
            &[because("vid-level-size", "no_limits")],
            sure,
            FactId::Size,
        );
        assert_eq!(r.verdict, Verdict::NotApplicable);
        let why = UnjudgedReason::NoLimits;
        assert!(whys(&r).contains(&("vid-level-size", why, false)));

        // Une perte : les images intactes ont été jugées ; pas si les paramètres sont douteux.
        let lost = [because("vid-level-rate", "damaged")];
        for (quality, partial) in [(sure, true), (FactsQuality::Doubtful, false)] {
            let r = judged(&lost, quality, FactId::Level);
            assert_eq!(r.verdict, Verdict::NotApplicable);
            let why = UnjudgedReason::Damaged;
            assert!(whys(&r).contains(&("vid-level-rate", why, partial)));
        }

        // Descripteur HEVC muet sur le balayage : sans objet là, il a servi au reste.
        let mut hevc = facts();
        hevc.seq.codec = Codec::Hevc;
        let mute = [because("vid-sys-descriptor", "scan_unsaid")];
        let j = Judge {
            unjudged: &mute,
            ..done(&hevc)
        };
        for fact in [FactId::Scan, FactId::Level] {
            let r = row(&j, fact);
            let descriptor = |w: &(&str, UnjudgedReason, bool)| w.0 == "vid-sys-descriptor";
            assert!(!whys(&r).iter().any(descriptor), "{:?}", r.unjudged);
        }

        // Sans descripteur dans la PMT, rien ne manque au flux.
        let none = [because("vid-sys-descriptor", "no_descriptor")];
        let r = judged(&none, sure, FactId::Profile);
        assert_eq!(r.verdict, Verdict::Ok);
        assert_eq!(r.unjudged.len(), 1);

        // Profil inconnu.
        let mut odd = facts();
        odd.profile = Some(ProfileFact {
            idc: 99,
            ..ProfileFact::default()
        });
        let r = row(&done(&odd), FactId::Chroma);
        assert_eq!(r.verdict, Verdict::NotApplicable);
        let why = UnjudgedReason::ProfileUnjudged;
        assert_eq!(whys(&r), [("vid-profile-tool", why, false)]);
    }

    /// Une sous-famille coupée n'est jamais tenue pour respectée, `systems` comprise, et la ligne le dit ;
    /// seule `dvb`, coupée par défaut, fait exception.
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn a_family_turned_off_is_said() {
        let f = facts();
        let on = done(&f);
        assert_eq!(row(&on, FactId::Profile).verdict, Verdict::Ok);
        let off = Judge {
            enabled: Some(Enabled::default().with(SubFamily::Systems, false)),
            ..done(&f)
        };
        for fact in [FactId::Profile, FactId::Level] {
            let r = row(&off, fact);
            assert_eq!(r.verdict, Verdict::NotApplicable, "{fact:?}");
            let why = ("vid-sys-descriptor", UnjudgedReason::Disabled, false);
            assert!(whys(&r).contains(&why), "{r:?}");
        }
        assert_eq!(row(&off, FactId::Size).verdict, Verdict::Ok);
    }

    /// Le SPS n'a peut-être jamais été lu par la passe : ses règles de syntaxe ne l'ont pas jugé.
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn a_skipped_parameter_set_is_not_judged() {
        let mut f = facts();
        f.sources.set(FactId::Crop, FactUnit::Sps, "champ");
        for (code, why) in [
            ("au_skipped", UnjudgedReason::AuSkipped),
            ("segment_unreachable", UnjudgedReason::SegmentUnreachable),
            ("start_lost", UnjudgedReason::StartLost),
            ("before_pmt", UnjudgedReason::BeforePmt),
        ] {
            let lost = [because("vid-level-rate", code)];
            let of = |quality| {
                let j = Judge {
                    quality,
                    unjudged: &lost,
                    ..done(&f)
                };
                row(&j, FactId::Crop)
            };
            assert_eq!(of(FactsQuality::Sure).verdict, Verdict::Ok);
            let r = of(FactsQuality::Partial);
            assert_eq!(r.verdict, Verdict::NotApplicable);
            assert_eq!(whys(&r), [("syn-h264-sps-crop", why, false)]);
        }
    }

    /// Relance entre le relevé de la passe et la lecture de la base : les résultats relevés n'existent
    /// plus, la fiche attend ceux de la nouvelle au lieu de tout dire conforme.
    #[covers("SHEET.VERDICT.01", "VCONF.RUN.01")]
    #[test]
    fn a_relaunch_during_the_read_is_not_a_clean_sheet() {
        use std::time::{Duration, Instant};
        let media = ma_open::Registry::mvp_opts(ma_open::OpenOptions {
            syntax: ma_open::Launch::OnDemand,
            ..ma_open::OpenOptions::default()
        })
        .open(
            ma_open::Location::File(ma_testkit::corpus_file("h264_level_rate")),
            std::sync::Arc::new(ma_open::FsResolver),
            &std::sync::Arc::new(ma_store::Workspace::temporary().unwrap()),
            ma_store::StoreOptions::default(),
        )
        .unwrap();
        let t0 = Instant::now();
        while !media.progress().complete {
            assert!(t0.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(2));
        }
        let video = media.videos()[0].id;
        let acc = media.syntax(video).unwrap();
        let sa = media.syntax_analysis().unwrap();
        let check = || {
            let run = sa
                .check_with(ma_open::CheckOptions {
                    conformance: Some(Enabled::default()),
                    first: None,
                })
                .unwrap();
            assert!(sa.wait(Duration::from_secs(120)).is_some());
            run
        };
        let of = |run| {
            let pass = Pass {
                run: Some(run),
                state: State::Done,
                enabled: Some(Enabled::default()),
                settled_to: u32::MAX,
                wait: None,
                gaps: sa.gaps(run, video),
            };
            sheet(media.as_ref(), &acc, (video, 0), &pass, &|| false).unwrap()
        };
        let bitrate = |s: &VideoSheet| {
            let row = s.rows.iter().find(|r| r.fact == FactName::Bitrate);
            row.unwrap().verdict
        };
        let old = check();
        assert_eq!(bitrate(&of(old)), Verdict::Error);
        let new = check();
        let late = of(old);
        assert_eq!(late.pass, PassState::Waiting);
        assert_eq!(bitrate(&late), Verdict::Pending);
        assert!(late.rows.iter().all(|r| r.verdict != Verdict::Ok));
        assert_eq!(bitrate(&of(new)), Verdict::Error);
    }

    /// Des métadonnées HDR qu'une perte a pu emporter ne sont pas dites « non déclarées ».
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn lost_metadata_is_not_undeclared() {
        let f = facts();
        let of = |quality| {
            row(
                &Judge {
                    quality,
                    ..done(&f)
                },
                FactId::Mastering,
            )
        };
        assert_eq!(of(FactsQuality::Sure).verdict, Verdict::NotDeclared);
        let r = of(FactsQuality::Partial);
        assert_eq!(r.verdict, Verdict::NotApplicable);
        assert_eq!(whys(&r), [("", UnjudgedReason::Damaged, false)]);

        // La raison est celle de l'image sans son début, sauf si une image abîmée y est aussi pour quelque chose.
        let j = Judge {
            quality: FactsQuality::Partial,
            ..done(&f)
        };
        for (start_lost, damaged, want) in [
            (LostWhy::Nothing, false, UnjudgedReason::StartLost),
            (LostWhy::BeforePmt, false, UnjudgedReason::BeforePmt),
            (LostWhy::Nothing, true, UnjudgedReason::Damaged),
        ] {
            let read = RatedFacts {
                facts: f.clone(),
                quality: j.quality,
                decode_idx: 0,
                start_lost: Some(start_lost),
                damaged,
            };
            let source = Source {
                read: &read,
                frame: None,
            };
            let r = j.row(FactId::Mastering, &source);
            assert_eq!(whys(&r), [("", want, false)]);
        }
    }

    /// Une mesure attend la fin de la passe ; elle n'est jamais « non déclarée ».
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn a_measure_waits_for_the_end() {
        let f = facts();
        let mut j = Judge {
            done: false,
            ..done(&f)
        };
        assert_eq!(row(&j, FactId::RapInterval).verdict, Verdict::Pending);
        j.done = true;
        assert_eq!(row(&j, FactId::RapInterval).verdict, Verdict::NotApplicable);
        j.measured = Some(MeasuredRow {
            seq: 0,
            max_bps: Some(5_000_000),
            rap_max: Some(90_000),
            rap_mean: None,
        });
        j.enabled = Some(Enabled::default().with(SubFamily::Dvb, true));
        let r = row(&j, FactId::RapInterval);
        let value = SheetValue::RapInterval {
            max: 90_000,
            mean: None,
        };
        assert_eq!((r.verdict, r.value), (Verdict::Ok, value));
        // Débit mesuré, rien de déclaré : la règle du débit mesuré le juge.
        let r = row(&j, FactId::Bitrate);
        assert_eq!(r.verdict, Verdict::Ok);
        assert!(matches!(
            r.value,
            SheetValue::Bitrate {
                measured_max: Some(5_000_000),
                ..
            }
        ));
    }

    /// HEVC codé en champs : la taille montrée est celle d'un champ, et la fiche le dit.
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn field_size_is_said() {
        let mut f = facts();
        for (coding, want) in [
            (PictureCoding::Fields, true),
            (PictureCoding::Mbaff, false),
            (PictureCoding::Frames, false),
        ] {
            f.coding = coding;
            let r = row(&done(&f), FactId::Size);
            assert!(
                matches!(r.value, SheetValue::Size { one_field, .. } if one_field == want),
                "{coding:?}"
            );
        }
    }

    /// Chaque fait a une règle, de conformité ou de syntaxe, sauf ceux de cette liste ; et chaque règle de
    /// syntaxe d'un fait est dans la table de son codec.
    #[covers("SHEET.VERDICT.01")]
    #[test]
    fn every_fact_has_a_rule_or_is_listed() {
        const WITHOUT: [FactId; 1] = [FactId::Mastering];
        for fact in FactId::ALL {
            let conf = RULES.iter().any(|r| r.facts.contains(&fact));
            let syn = SYNTAX
                .iter()
                .any(|(id, ..)| fact_of_syntax_rule(id) == Some(fact));
            assert_eq!(conf || syn, !WITHOUT.contains(&fact), "{fact:?}");
        }
        let catalog = include_str!("../../../locales/fr/engine.ftl");
        let mut known: Vec<&str> = (catalog.lines())
            .filter_map(|l| l.split_once(" =").map(|(id, _)| id))
            .filter(|id| fact_of_syntax_rule(id).is_some())
            .collect();
        let mut table: Vec<&str> = SYNTAX.iter().map(|r| r.0).collect();
        for (id, codec, _) in SYNTAX {
            let of = match codec {
                Codec::H264 => "syn-h264-",
                Codec::Hevc => "syn-hevc-",
                Codec::Mpeg2 => "syn-mpeg2-",
            };
            assert!(id.starts_with(of), "{id}");
        }
        known.sort_unstable();
        table.sort_unstable();
        assert_eq!(known, table);
    }
}
