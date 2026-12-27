//! Transport en TS (sous-famille `systems`), ISO/IEC 13818-1 (Rec. UIT-T H.222.0, 08/2023) : AUD de
//! chaque access unit H.264 et HEVC, descripteur vidéo de la PMT contre le SPS.
//!
//! **Descripteur.** Il vaut pour tout le flux que décrit sa PMT : une séquence peut avoir un niveau plus bas, ou un
//! profil inclus dans celui qu'il annonce (§2.6.65, §2.6.96, notes). Seul ce qui le **dépasse** est
//! une faute. Un drapeau de contrainte à 0 dans le SPS ne dit rien (H.264 §7.4.2.1.1) : il n'est pas
//! comparé.

use ma_core::descriptors::{AvcDescriptor, HevcDescriptor};
use ma_core::facts::{FactId, PictureCoding, ProfileFact, VideoFacts};
use ma_core::{Codec, Scan};

use crate::log::{Detail, Sink, text};
use crate::output::Entry;
use crate::tables::{h264_limits, h265_limits};
use crate::{Declared, TrackContext, Why, rule};

pub(crate) struct Systems {
    codec: Codec,
    /// Ceux de la séquence en cours.
    pub descriptors: Declared,
    /// Une entrée a été lue.
    started: bool,
    /// 1re entrée du flux, sans AUD : la capture a pu en couper le début. Séquence et image.
    first: Option<(u32, u32)>,
    /// Une access unit au début incertain a été lue dans la séquence.
    unsure: bool,
}

impl Systems {
    pub fn new(ctx: &TrackContext<'_>) -> Systems {
        Systems {
            codec: ctx.codec,
            descriptors: Declared::of(ctx),
            started: false,
            first: None,
            unsure: false,
        }
    }

    pub fn open(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        let d = self.descriptors.get();
        match (self.codec, d.avc, &d.hevc) {
            (Codec::Mpeg2, ..) => {}
            _ if self.descriptors.changed() => unknown(Why::PmtChanged, sink),
            (Codec::H264, Some(d), _) => avc(d, f, sink),
            (Codec::Hevc, _, Some(d)) => hevc(d, f, sink),
            _ => unknown(Why::NoDescriptor, sink),
        }
    }

    pub fn entry(&mut self, e: &Entry, sink: &mut Sink<'_>) {
        let first = !std::mem::replace(&mut self.started, true);
        if sink.quiet || e.units == 0 {
            return;
        }
        self.unsure |= e.unsure;
        if e.no_aud {
            let at = (sink.log.sequence(), sink.idx);
            if first {
                self.first = Some(at);
                return;
            }
            if let Some(before) = self.first.take() {
                self.missing(before, sink);
            }
            self.missing(at, sink);
        } else {
            self.first = None;
        }
    }

    fn missing(&self, at: (u32, u32), sink: &mut Sink<'_>) {
        let clause = if self.codec == Codec::H264 {
            "H.222.0 §2.14.1"
        } else {
            "H.222.0 §2.17.1"
        };
        sink.raise(at, &rule::SYS_AUD, "", true, || Detail {
            fact: Some(FactId::Delimiters),
            ..Detail::new(vec![text(clause)])
        });
    }

    /// Fin de la séquence.
    pub fn close(&mut self, sink: &mut Sink<'_>) {
        if std::mem::take(&mut self.unsure) {
            let sequence = sink.log.sequence();
            sink.log
                .not_judged(sequence, &rule::SYS_AUD, Why::Boundaries);
        }
    }

    /// Fin du flux : la 1re image n'est restée seule que si le flux n'en a pas d'autre.
    pub fn finish(&mut self, sink: &mut Sink<'_>) {
        if let Some((sequence, _)) = self.first.take() {
            sink.log.not_judged(sequence, &rule::SYS_AUD, Why::TooShort);
        }
    }
}

fn differs(
    field: &'static str,
    (declared, found): (String, String),
    (fact, clause): (FactId, &'static str),
    f: &VideoFacts,
    sink: &mut Sink<'_>,
) {
    sink.put(&rule::SYS_DESCRIPTOR, field, false, || Detail {
        fact: Some(fact),
        field: f.source(fact),
        values: vec![text(field), text(declared), text(found), text(clause)],
    });
}

fn unknown(why: Why, sink: &mut Sink<'_>) {
    let sequence = sink.log.sequence();
    sink.log.not_judged(sequence, &rule::SYS_DESCRIPTOR, why);
}

/// « 77 (Main) » ; le numéro seul si la norme ne le nomme pas.
pub(crate) fn profile_name(codec: Codec, idc: u8) -> String {
    let name = match (codec, idc) {
        (Codec::H264, 66) => "Baseline",
        (Codec::H264, 77) | (Codec::Hevc, 1) => "Main",
        (Codec::H264, 88) => "Extended",
        (Codec::H264, 100) => "High",
        (Codec::H264, 110) => "High 10",
        (Codec::H264, 122) => "High 4:2:2",
        (Codec::H264, 244) => "High 4:4:4 Predictive",
        (Codec::H264, 44) => "CAVLC 4:4:4 Intra",
        (Codec::Hevc, 2) => "Main 10",
        (Codec::Hevc, 3) => "Main Still Picture",
        (Codec::Hevc, 4) => "Range Extensions",
        _ => return idc.to_string(),
    };
    format!("{idc} ({name})")
}

/// Le flux de profil `p` entre-t-il dans le profil `declared` ? `None` : rien ne le dit.
fn avc_fits(p: ProfileFact, declared: u8) -> Option<bool> {
    /// Chacun contient les précédents (H.264 §A.2).
    const CHAIN: [u8; 5] = [77, 100, 110, 122, 244];
    let flag = |mask: u32| p.compat & mask != 0;
    let rank = |idc: u8| CHAIN.iter().position(|c| *c == idc);
    match declared {
        _ if p.idc == declared => Some(true),
        66 if flag(0x80) => Some(true),
        88 if flag(0x20) => Some(true),
        // Un profil Constrained Baseline entre dans Main, donc dans High et au-delà.
        77 | 100 | 110 | 122 | 244 if flag(0x40) => Some(true),
        66 => rank(p.idc).map(|_| false),
        _ => Some(rank(p.idc)? <= rank(declared)?),
    }
}

fn avc(d: AvcDescriptor, f: &VideoFacts, sink: &mut Sink<'_>) {
    const CLAUSE: &str = "H.222.0 §2.6.64";
    let (Some(p), Some(l)) = (f.profile, f.level) else {
        return;
    };
    match avc_fits(p, d.profile_idc) {
        Some(true) => {}
        Some(false) => {
            let names = [d.profile_idc, p.idc].map(|i| profile_name(Codec::H264, i));
            let at = (FactId::Profile, CLAUSE);
            differs("profile_idc", names.into(), at, f, sink);
        }
        None => unknown(Why::Undecided, sink),
    }
    // Rang des niveaux : 1b est entre 1 et 1.1.
    let level = |idc: u8, flags: u32, profile: u8| {
        let name = h264_limits(idc, flags & 0x10 != 0, profile)?.level;
        Some((
            if name == "1b" {
                105
            } else {
                u32::from(idc) * 10
            },
            name,
        ))
    };
    match (
        level(d.level_idc, d.constraints.into(), d.profile_idc),
        level(l.idc, p.compat, p.idc),
    ) {
        (Some(declared), Some(found)) => {
            if found.0 > declared.0 {
                let names = (declared.1.to_owned(), found.1.to_owned());
                differs("level_idc", names, (FactId::Level, CLAUSE), f, sink);
            }
        }
        _ => unknown(Why::NoLimits, sink),
    }
}

fn hevc_fits(p: ProfileFact, declared: u8) -> Option<bool> {
    if p.idc == declared || (declared < 32 && p.compat & (0x8000_0000 >> declared) != 0) {
        return Some(true);
    }
    match (declared, p.idc) {
        // Main, Main 10 et Main Still Picture (§A.3.2 à §A.3.4).
        (2, 1 | 3) | (1, 3) => Some(true),
        (1 | 3, 2) | (1..=3, 4..=11) | (3, 1) => Some(false),
        _ => None,
    }
}

fn hevc(d: &HevcDescriptor, f: &VideoFacts, sink: &mut Sink<'_>) {
    const CLAUSE: &str = "H.222.0 §2.6.95";
    let (Some(p), Some(l)) = (f.profile, f.level) else {
        return;
    };
    // Les champs valent alors pour les sous-couches citées, pas pour les `general_*` du SPS.
    if d.temporal_ids.is_some() {
        return unknown(Why::SubLayers, sink);
    }
    match hevc_fits(p, d.profile_idc) {
        _ if d.profile_space != 0 || p.space.is_some_and(|s| s != 0) => {
            unknown(Why::Undecided, sink);
        }
        Some(true) => {}
        Some(false) => {
            let names = [d.profile_idc, p.idc].map(|i| profile_name(Codec::Hevc, i));
            let at = (FactId::Profile, CLAUSE);
            differs("profile_idc", names.into(), at, f, sink);
        }
        None => unknown(Why::Undecided, sink),
    }
    let high = l.high_tier == Some(true);
    if high && !d.tier {
        let names = ("Main".to_owned(), "High".to_owned());
        differs("tier_flag", names, (FactId::Level, CLAUSE), f, sink);
    }
    let level = |idc| h265_limits(idc, false).map(|l| l.level);
    match (level(d.level_idc), level(l.idc)) {
        (Some(declared), Some(found)) => {
            if l.idc > d.level_idc {
                let names = (declared.to_owned(), found.to_owned());
                differs("level_idc", names, (FactId::Level, CLAUSE), f, sink);
            }
        }
        _ => unknown(Why::NoLimits, sink),
    }
    let scans = match (d.progressive_source, d.interlaced_source, f.seq.scan) {
        (true, false, Scan::Interlaced) => Some(("progressive", "interlaced")),
        (false, true, Scan::Progressive) => Some(("interlaced", "progressive")),
        _ => None,
    };
    if let Some((declared, found)) = scans {
        let names = (declared.to_owned(), found.to_owned());
        differs("source_scan", names, (FactId::Scan, CLAUSE), f, sink);
    }
    // Ni l'un ni l'autre, ou les deux : le descripteur ne dit pas le balayage.
    let says_scan = d.progressive_source != d.interlaced_source && f.seq.scan != Scan::Unknown;
    if !says_scan && !d.frame_only {
        unknown(Why::ScanUnsaid, sink);
    }
    if d.frame_only && f.coding == PictureCoding::Fields {
        let names = ("1".to_owned(), "0".to_owned());
        let field = "frame_only_constraint_flag";
        differs(field, names, (FactId::Scan, CLAUSE), f, sink);
    }
    // 0 : SDR ; 1 : gamut large seul ; 3 : rien n'est dit (table 2-114).
    if d.hdr_wcg_idc == 3 && matches!(f.transfer, Some(16 | 18)) {
        unknown(Why::TransferUnsaid, sink);
    }
    if let (0 | 1, Some(t @ (16 | 18))) = (d.hdr_wcg_idc, f.transfer) {
        let found = if t == 16 { "PQ" } else { "HLG" };
        let names = (d.hdr_wcg_idc.to_string(), found.to_owned());
        differs("HDR_WCG_idc", names, (FactId::Transfer, CLAUSE), f, sink);
    }
}
