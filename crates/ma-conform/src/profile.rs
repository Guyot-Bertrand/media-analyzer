//! Profils : outils interdits, drapeaux contredits, profils non jugés (sous-famille `profile`).
//!
//! Le profil désigné par `profile_idc` est jugé par `vid-profile-tool`. Ce qu'annoncent en plus
//! les drapeaux (`constraint_set*_flag`, `general_profile_compatibility_flag[ j ]`…) l'est par
//! `vid-profile-constraint`, une fois par drapeau, et seulement pour un outil que le profil
//! déclaré admet : une même cause ne donne jamais deux messages.
//!
//! Non vérifié ici, faute d'être lu ou parce que la donnée est dans les macroblocs : listes de
//! mise à l'échelle et `qpprime_y_zero_transform_bypass_flag` (H.264), drapeaux de
//! `sps_range_extension` et `log2_max_transform_skip_block_size_minus2` (HEVC), nombre de bits
//! par bloc.

use ma_core::facts::{Entropy, FactId, FactSource, FactUnit, PictureCoding, VideoFacts};
use ma_core::{Chroma, Codec, Interp, Param};

use crate::log::{Detail, Sink, text, uint};
use crate::rule;

/// Outil trouvé hors de ce que permet un profil.
struct Hit {
    tool: &'static str,
    fact: FactId,
    field: Option<FactSource>,
    value: Param,
    limit: Param,
}

impl Hit {
    fn new(tool: &'static str, fact: FactId, unit: FactUnit, field: &'static str) -> Hit {
        Hit {
            field: Some(FactSource { unit, field }),
            ..Hit::pictures(tool)
        }
        .on(fact)
    }

    /// Outil vu dans les images, sans champ dans un jeu de paramètres.
    fn pictures(tool: &'static str) -> Hit {
        Hit {
            tool,
            fact: FactId::Profile,
            field: None,
            value: text("none"),
            limit: text("none"),
        }
    }

    fn on(mut self, fact: FactId) -> Hit {
        self.fact = fact;
        self
    }

    fn values(mut self, value: Param, limit: Param) -> Hit {
        self.value = value;
        self.limit = limit;
        self
    }
}

/// Ce qu'annonce un drapeau : les limites `limits` d'un profil, ou une propriété du flux.
struct Claim<L> {
    flag: &'static str,
    /// Paramètre `claim` du message.
    says: &'static str,
    clause: &'static str,
    limits: L,
}

/// Lève les écarts au profil déclaré (`base`), puis à ce qu'annoncent les drapeaux `claims`.
/// `per_picture` : outil des images, compté à chacune.
fn report<L>(
    sink: &mut Sink<'_>,
    (name, clause, base): (&str, &'static str, &L),
    claims: impl IntoIterator<Item = Claim<L>>,
    per_picture: bool,
    check: impl Fn(&L, &mut Vec<Hit>),
) {
    let mut found = Vec::new();
    check(base, &mut found);
    let known: Vec<&'static str> = found.iter().map(|h| h.tool).collect();
    for h in found {
        sink.put(&rule::PROFILE_TOOL, h.tool, per_picture, || Detail {
            fact: Some(h.fact),
            field: h.field,
            values: vec![text(h.tool), text(name), h.value, h.limit, text(clause)],
        });
    }
    for c in claims {
        let mut hits = Vec::new();
        check(&c.limits, &mut hits);
        if let Some(h) = hits.into_iter().find(|h| !known.contains(&h.tool)) {
            contradicted(sink, c.flag, c.says, h, c.clause, per_picture);
        }
    }
}

/// `flag` annonce `claim`, que contredit `hit`.
fn contradicted(
    sink: &mut Sink<'_>,
    flag: &'static str,
    claim: &str,
    hit: Hit,
    clause: &'static str,
    per_picture: bool,
) {
    // Un tableau de drapeaux n'a qu'un nom de champ dans l'arbre de syntaxe.
    let field = flag.split_once('[').map_or(flag, |(name, _)| name);
    sink.put(&rule::PROFILE_CONSTRAINT, flag, per_picture, || Detail {
        fact: Some(FactId::Profile),
        field: Some(FactSource {
            unit: FactUnit::Sps,
            field,
        }),
        values: vec![
            text(flag),
            text(claim),
            text(hit.tool),
            hit.value,
            hit.limit,
            text(clause),
        ],
    });
}

/// Une information par séquence pour le profil, une pour le niveau.
pub(crate) fn unjudged(
    sink: &mut Sink<'_>,
    reason: &'static str,
    profile: impl Into<String>,
    (unit, field): (FactUnit, &'static str),
) {
    let (fact, cause) = if reason.starts_with("level") {
        (FactId::Level, "level")
    } else if reason == "dvb" {
        (FactId::Profile, "dvb")
    } else {
        (FactId::Profile, "")
    };
    let profile = profile.into();
    sink.put(&rule::PROFILE_UNJUDGED, cause, false, || Detail {
        fact: Some(fact),
        field: Some(FactSource { unit, field }),
        values: vec![text(reason), text(profile)],
    });
}

/// Tier High déclaré à un niveau qui n'en a pas (H.265 §A.4.1 : sous le niveau 4).
pub(crate) fn forbidden_tier(sink: &mut Sink<'_>, level: &'static str) {
    let flag = "general_tier_flag";
    sink.put(&rule::PROFILE_CONSTRAINT, flag, false, || Detail {
        fact: Some(FactId::Level),
        field: Some(FactSource {
            unit: FactUnit::Sps,
            field: flag,
        }),
        values: vec![
            text(flag),
            text(level),
            text("flag_one"),
            text("none"),
            text("none"),
            text("H.265 §A.4.1"),
        ],
    });
}

/// Le profil déclaré est de ceux que la crate juge ; les autres sont dits par
/// `vid-profile-unjudged`, qui annonce que leurs limites ne sont pas vérifiées.
pub(crate) fn is_judged(f: &VideoFacts) -> bool {
    match (f.codec(), f.profile) {
        (_, None) => false,
        (Codec::H264, Some(p)) => avc_profile(p.idc).is_some(),
        (Codec::Hevc, Some(_)) => Hevc::from_facts(f).is_some_and(|h| h.base().is_some()),
        (Codec::Mpeg2, Some(p)) => Mpeg2::from_facts(p.idc, f).profile().is_some(),
    }
}

/// H.264 : un drapeau annonce un profil Intra, seul à limiter les références et le réordonnancement.
pub(crate) fn is_avc_intra(f: &VideoFacts) -> bool {
    f.codec() == Codec::H264
        && Avc::from_facts(f).is_some_and(|a| {
            avc_profile(a.idc).is_some_and(|(_, l)| l.intra) || a.claims().any(|c| c.limits.intra)
        })
}

pub(crate) fn name_of(profile: Interp) -> Option<&'static str> {
    match profile {
        Interp::Name(n) => Some(n),
        Interp::Msg(_) => None,
    }
}

fn chroma_idc(c: Chroma) -> u8 {
    match c {
        Chroma::Monochrome => 0,
        Chroma::C420 => 1,
        Chroma::C422 => 2,
        Chroma::C444 => 3,
    }
}

fn chroma_name(idc: u8) -> Param {
    text(match idc {
        0 => "4:0:0",
        1 => "4:2:0",
        2 => "4:2:2",
        _ => "4:4:4",
    })
}

/// Profondeur au-delà de `max` : luminance et chrominance font un seul outil ; la plus grande.
fn bit_depth(luma: u8, chroma: u8, max: u8, hits: &mut Vec<Hit>) {
    let depth = luma.max(chroma);
    if depth > max {
        let field = if luma > max {
            "bit_depth_luma_minus8"
        } else {
            "bit_depth_chroma_minus8"
        };
        hits.push(
            Hit::new("bit_depth", FactId::BitDepth, FactUnit::Sps, field)
                .values(uint(depth), uint(max)),
        );
    }
}

/// Juge les faits d'une séquence (règles « P »).
pub(crate) fn judge_facts(f: &VideoFacts, sink: &mut Sink<'_>) {
    match f.codec() {
        Codec::H264 => {
            if let Some(set) = Avc::from_facts(f) {
                set.judge(sink);
            }
        }
        Codec::Hevc => {
            if let Some(set) = Hevc::from_facts(f) {
                set.judge(sink);
            }
        }
        Codec::Mpeg2 => match f.profile {
            None => unjudged(
                sink,
                "mpeg1",
                "MPEG-1",
                (FactUnit::SequenceHeader, "sequence_header_code"),
            ),
            Some(p) => Mpeg2::from_facts(p.idc, f).judge(sink),
        },
    }
}

// --- H.264 (§A.2) ------------------------------------------------------------------------------

/// Ce qu'un profil H.264 admet.
#[allow(clippy::struct_excessive_bools)] // un par ligne de la clause
#[derive(Clone, Copy)]
struct AvcLimits {
    chroma: u8,
    depth: u8,
    interlace: bool,
    cabac: bool,
    transform_8x8: bool,
    /// `chroma_format_idc` et les éléments qui le suivent peuvent être dans le SPS.
    high_syntax: bool,
    slice_groups: u8,
    redundant: bool,
    weighted: bool,
    b: bool,
    /// Slices SP et SI, et partitions de données.
    switching: bool,
    /// Profil Intra : images IDR seules, sans image de référence ni réordonnancement.
    intra: bool,
}

/// Aucune limite : base d'un drapeau qui n'en pose qu'une.
const AVC_ANY: AvcLimits = AvcLimits {
    chroma: 3,
    depth: u8::MAX,
    interlace: true,
    cabac: true,
    transform_8x8: true,
    high_syntax: true,
    slice_groups: u8::MAX,
    redundant: true,
    weighted: true,
    b: true,
    switching: true,
    intra: false,
};
/// §A.2.1.
const AVC_BASELINE: AvcLimits = AvcLimits {
    chroma: 1,
    depth: 8,
    interlace: false,
    cabac: false,
    transform_8x8: false,
    high_syntax: false,
    slice_groups: 8,
    redundant: true,
    weighted: false,
    b: false,
    switching: false,
    intra: false,
};
/// §A.2.2.
const AVC_MAIN: AvcLimits = AvcLimits {
    slice_groups: 1,
    redundant: false,
    transform_8x8: false,
    high_syntax: false,
    switching: false,
    chroma: 1,
    depth: 8,
    ..AVC_ANY
};
/// §A.2.3.
const AVC_EXTENDED: AvcLimits = AvcLimits {
    cabac: false,
    transform_8x8: false,
    high_syntax: false,
    slice_groups: 8,
    chroma: 1,
    depth: 8,
    ..AVC_ANY
};
/// §A.2.4.
const AVC_HIGH: AvcLimits = AvcLimits {
    transform_8x8: true,
    high_syntax: true,
    ..AVC_MAIN
};
/// §A.2.5.
const AVC_HIGH10: AvcLimits = AvcLimits {
    depth: 10,
    ..AVC_HIGH
};
/// §A.2.6.
const AVC_HIGH422: AvcLimits = AvcLimits {
    chroma: 2,
    ..AVC_HIGH10
};
/// §A.2.7.
const AVC_HIGH444: AvcLimits = AvcLimits {
    chroma: 3,
    depth: 14,
    ..AVC_HIGH
};

const fn avc_intra(l: AvcLimits) -> AvcLimits {
    AvcLimits { intra: true, ..l }
}

/// Clause et limites du profil que désigne `profile_idc` seul ; `None` : non jugé.
fn avc_profile(idc: u8) -> Option<(&'static str, AvcLimits)> {
    Some(match idc {
        66 => ("H.264 §A.2.1", AVC_BASELINE),
        77 => ("H.264 §A.2.2", AVC_MAIN),
        88 => ("H.264 §A.2.3", AVC_EXTENDED),
        100 => ("H.264 §A.2.4", AVC_HIGH),
        110 => ("H.264 §A.2.5", AVC_HIGH10),
        122 => ("H.264 §A.2.6", AVC_HIGH422),
        244 => ("H.264 §A.2.7", AVC_HIGH444),
        44 => {
            let l = AvcLimits {
                cabac: false,
                ..avc_intra(AVC_HIGH444)
            };
            ("H.264 §A.2.11", l)
        }
        _ => return None,
    })
}

/// Profils des annexes G, H, I et J, jamais jugés.
fn avc_other_profile(idc: u8) -> Option<&'static str> {
    Some(match idc {
        83 => "Scalable Baseline",
        86 => "Scalable High",
        118 => "Multiview High",
        128 => "Stereo High",
        134 => "MFC High",
        135 => "MFC Depth High",
        138 => "Multiview Depth High",
        139 => "Enhanced Multiview Depth High",
        _ => return None,
    })
}

/// Ce que déclarent un SPS et un PPS H.264 ; `None` : inconnu (faits sans PPS).
pub(crate) struct Avc {
    idc: u8,
    flags: u8,
    /// Nom du profil, drapeaux compris (« Constrained Baseline »).
    name: &'static str,
    chroma: u8,
    depth: (u8, u8),
    frame_mbs_only: bool,
    ref_frames: Option<u8>,
    reorder: Option<u32>,
    dpb: Option<u32>,
    cabac: Option<bool>,
    transform_8x8: Option<bool>,
    slice_groups: Option<u8>,
    redundant: Option<bool>,
    weighted: Option<bool>,
}

impl Avc {
    fn from_facts(f: &VideoFacts) -> Option<Avc> {
        let p = f.profile?;
        Some(Avc {
            idc: p.idc,
            flags: u8::try_from(p.compat).unwrap_or(0),
            name: name_of(f.seq.profile).unwrap_or(""),
            chroma: chroma_idc(f.seq.chroma),
            depth: (f.seq.bit_depth_luma, f.seq.bit_depth_chroma),
            frame_mbs_only: f.coding == PictureCoding::Frames,
            ref_frames: f.references.max_ref_frames,
            reorder: f.output.max_reorder,
            dpb: f.references.dpb,
            cabac: f.entropy.map(|e| e == Entropy::Cabac),
            transform_8x8: f.transform_8x8,
            slice_groups: None,
            redundant: None,
            weighted: None,
        })
    }

    pub fn new(sps: &ma_h264::Sps, pps: &ma_h264::Pps) -> Avc {
        let known = pps.core_ok;
        Avc {
            slice_groups: known.then_some(pps.slice_groups),
            redundant: known.then_some(pps.redundant_pic_cnt_present),
            weighted: known.then_some(pps.weighted_pred || pps.weighted_bipred_idc != 0),
            ..Avc::from_facts(&ma_h264::facts(sps, Some(pps))).unwrap_or(Avc {
                idc: sps.profile_idc,
                flags: sps.constraint_flags,
                name: "",
                chroma: sps.chroma_format_idc,
                depth: (sps.bit_depth_luma, sps.bit_depth_chroma),
                frame_mbs_only: sps.frame_mbs_only,
                ref_frames: None,
                reorder: None,
                dpb: None,
                cabac: None,
                transform_8x8: None,
                slice_groups: None,
                redundant: None,
                weighted: None,
            })
        }
    }

    fn cs(&self, n: u8) -> bool {
        self.flags & (0x80 >> n) != 0
    }

    /// Ce qu'annoncent les drapeaux (§7.4.2.1.1) en plus de `profile_idc`.
    fn claims(&self) -> impl Iterator<Item = Claim<AvcLimits>> {
        let own = "H.264 §7.4.2.1.1";
        let set = |on: bool, flag, says, clause, limits| {
            on.then_some(Claim {
                flag,
                says,
                clause,
                limits,
            })
        };
        let intra = match self.idc {
            100 | 110 => Some(("High 10 Intra", "H.264 §A.2.8", AVC_HIGH10)),
            122 => Some(("High 4:2:2 Intra", "H.264 §A.2.9", AVC_HIGH422)),
            244 => Some(("High 4:4:4 Intra", "H.264 §A.2.10", AVC_HIGH444)),
            _ => None,
        };
        let idc = self.idc;
        [
            set(
                self.cs(0) && idc != 66,
                "constraint_set0_flag",
                "Baseline",
                "H.264 §A.2.1",
                AVC_BASELINE,
            ),
            set(
                self.cs(1) && idc != 77,
                "constraint_set1_flag",
                "Main",
                "H.264 §A.2.2",
                AVC_MAIN,
            ),
            set(
                self.cs(2) && idc != 88,
                "constraint_set2_flag",
                "Extended",
                "H.264 §A.2.3",
                AVC_EXTENDED,
            ),
            intra.and_then(|(claim, clause, l)| {
                set(
                    self.cs(3),
                    "constraint_set3_flag",
                    claim,
                    clause,
                    avc_intra(l),
                )
            }),
            set(
                self.cs(4) && matches!(idc, 77 | 88 | 100 | 110),
                "constraint_set4_flag",
                "frames",
                own,
                AvcLimits {
                    interlace: false,
                    ..AVC_ANY
                },
            ),
            set(
                self.cs(5) && matches!(idc, 77 | 88 | 100),
                "constraint_set5_flag",
                "no_b",
                own,
                AvcLimits {
                    b: false,
                    ..AVC_ANY
                },
            ),
        ]
        .into_iter()
        .flatten()
    }

    pub fn judge(&self, sink: &mut Sink<'_>) {
        let Some((clause, base)) = avc_profile(self.idc) else {
            let field = (FactUnit::Sps, "profile_idc");
            match avc_other_profile(self.idc) {
                Some(n) => unjudged(sink, "scope", n, field),
                None => unjudged(sink, "unknown", format!("profile_idc {}", self.idc), field),
            }
            return;
        };
        if self.idc == 44 && !self.cs(3) {
            contradicted(
                sink,
                "constraint_set3_flag",
                self.name,
                Hit::pictures("flag_zero"),
                "H.264 §7.4.2.1.1",
                false,
            );
        }
        report(
            sink,
            (self.name, clause, &base),
            self.claims(),
            false,
            |l, hits| self.check(l, hits),
        );
    }

    fn check(&self, l: &AvcLimits, hits: &mut Vec<Hit>) {
        use FactUnit::{Pps, Sps};
        // En premier : la contradiction tient au profil, quels que soient les outils employés.
        if matches!(self.idc, 44 | 100 | 110 | 122 | 244) && !l.high_syntax {
            hits.push(Hit::new(
                "high_syntax",
                FactId::Profile,
                Sps,
                "chroma_format_idc",
            ));
        }
        if self.chroma > l.chroma {
            hits.push(
                Hit::new("chroma", FactId::Chroma, Sps, "chroma_format_idc")
                    .values(chroma_name(self.chroma), chroma_name(l.chroma)),
            );
        }
        bit_depth(self.depth.0, self.depth.1, l.depth, hits);
        if !self.frame_mbs_only && !l.interlace {
            hits.push(Hit::new(
                "interlace",
                FactId::Scan,
                Sps,
                "frame_mbs_only_flag",
            ));
        }
        if self.cabac == Some(true) && !l.cabac {
            hits.push(Hit::new(
                "cabac",
                FactId::Entropy,
                Pps,
                "entropy_coding_mode_flag",
            ));
        }
        if self.transform_8x8 == Some(true) && !l.transform_8x8 {
            hits.push(Hit::new(
                "transform_8x8",
                FactId::Profile,
                Pps,
                "transform_8x8_mode_flag",
            ));
        }
        if let Some(n) = self.slice_groups.filter(|n| *n > l.slice_groups) {
            hits.push(
                Hit::new(
                    "slice_groups",
                    FactId::Profile,
                    Pps,
                    "num_slice_groups_minus1",
                )
                .values(uint(n), uint(l.slice_groups)),
            );
        }
        if self.redundant == Some(true) && !l.redundant {
            hits.push(Hit::new(
                "redundant_pictures",
                FactId::Profile,
                Pps,
                "redundant_pic_cnt_present_flag",
            ));
        }
        if self.weighted == Some(true) && !l.weighted {
            hits.push(Hit::new(
                "weighted_prediction",
                FactId::Profile,
                Pps,
                "weighted_pred_flag",
            ));
        }
        if l.intra {
            self.check_intra(hits);
        }
    }

    /// Profil Intra : ni référence, ni réordonnancement, ni image gardée.
    fn check_intra(&self, hits: &mut Vec<Hit>) {
        use FactUnit::Sps;
        if let Some(n) = self.ref_frames.filter(|n| *n > 0) {
            hits.push(
                Hit::new(
                    "reference_frames",
                    FactId::References,
                    Sps,
                    "max_num_ref_frames",
                )
                .values(uint(n), uint(0u8)),
            );
        }
        if let Some(n) = self.reorder.filter(|n| *n > 0) {
            hits.push(
                Hit::new(
                    "reordering",
                    FactId::OutputOrder,
                    Sps,
                    "max_num_reorder_frames",
                )
                .values(uint(n), uint(0u8)),
            );
        }
        if let Some(n) = self.dpb.filter(|n| *n > 0) {
            hits.push(
                Hit::new(
                    "dpb_size",
                    FactId::References,
                    Sps,
                    "max_dec_frame_buffering",
                )
                .values(uint(n), uint(0u8)),
            );
        }
    }

    /// Outils d'une slice ; `slice_type` : 0 à 9 (table 7-6).
    pub fn judge_slice(&self, idr: bool, slice_type: u8, sink: &mut Sink<'_>) {
        self.judge_images(sink, |l, hits| {
            match slice_type % 5 {
                1 if !l.b => hits.push(Hit::pictures("b_slices")),
                3 | 4 if !l.switching => hits.push(Hit::pictures("sp_si_slices")),
                _ => {}
            }
            if l.intra && !idr {
                hits.push(Hit::pictures("non_idr_pictures"));
            }
        });
    }

    /// Partition de données (NAL 2 à 4).
    pub fn judge_partition(&self, sink: &mut Sink<'_>) {
        self.judge_images(sink, |l, hits| {
            if !l.switching {
                hits.push(Hit::pictures("data_partitioning"));
            }
        });
    }

    fn judge_images(&self, sink: &mut Sink<'_>, check: impl Fn(&AvcLimits, &mut Vec<Hit>)) {
        if let Some((clause, base)) = avc_profile(self.idc) {
            let base = (self.name, clause, &base);
            report(sink, base, self.claims(), true, check);
        }
    }
}

// --- HEVC (§A.3) -------------------------------------------------------------------------------

/// Ce qu'un profil HEVC admet ; tuiles : mêmes règles pour tous (§A.3.2 à §A.3.5).
#[allow(clippy::struct_excessive_bools)] // un par ligne de la clause
#[derive(Clone, Copy)]
struct HevcLimits {
    chroma: (u8, u8),
    depth: u8,
    chroma_qp_offsets: bool,
    /// `separate_colour_plane_flag` = 1.
    separate_planes: bool,
    intra: bool,
    still: bool,
    fields: bool,
}

const HEVC_MAIN: HevcLimits = HevcLimits {
    chroma: (1, 1),
    depth: 8,
    chroma_qp_offsets: false,
    separate_planes: true, // sans objet : 4:2:0 seul
    intra: false,
    still: false,
    fields: true,
};
const HEVC_MAIN10: HevcLimits = HevcLimits {
    depth: 10,
    ..HEVC_MAIN
};
const HEVC_STILL: HevcLimits = HevcLimits {
    still: true,
    ..HEVC_MAIN
};
const HEVC_ANY: HevcLimits = HevcLimits {
    chroma: (0, 3),
    depth: u8::MAX,
    chroma_qp_offsets: true,
    ..HEVC_MAIN
};

/// Limites d'un profil d'extension de plage (table A.1), par son nom ; `None` : la combinaison
/// des drapeaux de contrainte n'en désigne aucun (table A.2).
fn range_limits(name: &str) -> Option<HevcLimits> {
    let (chroma, depth) = match name
        .trim_end_matches(" Intra")
        .trim_end_matches(" Still Picture")
    {
        "Monochrome" => (0, 8),
        "Monochrome 10" => (0, 10),
        "Monochrome 12" => (0, 12),
        "Monochrome 16" => (0, 16),
        "Main" => (1, 8),
        "Main 10" => (1, 10),
        "Main 12" => (1, 12),
        "Main 4:2:2 10" => (2, 10),
        "Main 4:2:2 12" => (2, 12),
        "Main 4:4:4" => (3, 8),
        "Main 4:4:4 10" => (3, 10),
        "Main 4:4:4 12" => (3, 12),
        "Main 4:4:4 16" => (3, 16),
        _ => return None,
    };
    Some(HevcLimits {
        chroma: (0, chroma),
        depth,
        chroma_qp_offsets: chroma >= 2,
        separate_planes: false,
        intra: name.ends_with(" Intra"),
        still: name.ends_with(" Still Picture"),
        fields: true,
    })
}

/// Noms des drapeaux de compatibilité jugés, à l'indice `j − 1`.
const COMPAT_FLAGS: [&str; 4] = [
    "general_profile_compatibility_flag[1]",
    "general_profile_compatibility_flag[2]",
    "general_profile_compatibility_flag[3]",
    "general_profile_compatibility_flag[4]",
];

/// Ce que déclarent un SPS et un PPS HEVC ; `None` : inconnu (faits sans PPS ou sans VUI).
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe
pub(crate) struct Hevc {
    idc: u8,
    space: u8,
    compat: u32,
    /// `general_one_picture_only_constraint_flag`.
    one_picture: bool,
    /// `None` : profil réservé.
    name: Option<&'static str>,
    level_idc: u8,
    chroma: u8,
    depth: (u8, u8),
    dpb: Option<u32>,
    fields: bool,
    frame_only: bool,
    /// Tuiles (plus d'une, ou `tiles_enabled_flag`) avec WPP.
    tiles_and_wavefronts: bool,
    /// Plus petites largeur de colonne et hauteur de ligne de tuiles, en échantillons.
    tile_size: Option<(u32, u32)>,
    chroma_qp_offsets: bool,
    separate_planes: bool,
}

impl Hevc {
    fn from_facts(f: &VideoFacts) -> Option<Hevc> {
        let p = f.profile?;
        let tiles = f.tiles;
        Some(Hevc {
            idc: p.idc,
            space: p.space.unwrap_or(0),
            compat: p.compat,
            one_picture: p.constraints & 0b10 != 0,
            name: name_of(f.seq.profile),
            level_idc: f.level.map_or(0, |l| l.idc),
            chroma: chroma_idc(f.seq.chroma),
            depth: (f.seq.bit_depth_luma, f.seq.bit_depth_chroma),
            dpb: f.references.dpb,
            fields: f.coding == PictureCoding::Fields,
            frame_only: false,
            tiles_and_wavefronts: tiles
                .is_some_and(|t| t.wavefront && (t.columns > 1 || t.rows > 1)),
            tile_size: None,
            chroma_qp_offsets: false,
            separate_planes: false,
        })
    }

    pub fn new(sps: &ma_h265::Sps, pps: &ma_h265::Pps) -> Hevc {
        let f = ma_h265::facts(sps, None, Some(pps));
        let tile_size = pps.tiles.as_ref().and_then(|_| {
            let g = ma_h265::tile_grid(sps, pps);
            let least = |bounds: &[u32]| {
                let sizes = bounds.windows(2).map(|w| w[1].saturating_sub(w[0]));
                Some(sizes.min()?.saturating_mul(u32::from(g.ctb)))
            };
            Some((least(&g.col_bd)?, least(&g.row_bd)?))
        });
        Hevc {
            frame_only: sps.ptl.frame_only,
            tiles_and_wavefronts: pps.tiles.is_some() && pps.entropy_coding_sync,
            tile_size,
            chroma_qp_offsets: pps.core_ok && pps.chroma_qp_offset_list_enabled,
            separate_planes: sps.separate_colour_plane,
            ..Hevc::from_facts(&f).unwrap_or(Hevc {
                idc: sps.ptl.profile_idc,
                space: sps.ptl.profile_space,
                compat: sps.ptl.compatibility,
                one_picture: false,
                name: None,
                level_idc: sps.ptl.level_idc,
                chroma: sps.chroma_format_idc,
                depth: (sps.bit_depth_luma, sps.bit_depth_chroma),
                dpb: None,
                fields: false,
                frame_only: false,
                tiles_and_wavefronts: false,
                tile_size: None,
                chroma_qp_offsets: false,
                separate_planes: false,
            })
        }
    }

    /// Nom, clause et limites du profil déclaré ; `None` : non jugé.
    fn base(&self) -> Option<(&'static str, &'static str, HevcLimits)> {
        if self.space != 0 {
            return None;
        }
        let name = self.name?;
        match self.idc {
            1 => Some((name, "H.265 §A.3.2", HEVC_MAIN)),
            2 => Some((name, "H.265 §A.3.3", HEVC_MAIN10)),
            3 => Some((name, "H.265 §A.3.4", HEVC_STILL)),
            4 => Some((name, "H.265 §A.3.5", range_limits(name)?)),
            _ => None,
        }
    }

    fn compatible(&self, j: u8) -> bool {
        self.compat & (0x8000_0000 >> j) != 0
    }

    /// Ce qu'annoncent les drapeaux en plus de `general_profile_idc`.
    fn claims(&self) -> impl Iterator<Item = Claim<HevcLimits>> {
        let profiles = [
            (1u8, "Main", "H.265 §A.3.2", HEVC_MAIN),
            (2, "Main 10", "H.265 §A.3.3", HEVC_MAIN10),
            (3, "Main Still Picture", "H.265 §A.3.4", HEVC_STILL),
        ]
        .map(|(j, says, clause, limits)| {
            (j != self.idc && self.compatible(j)).then_some(Claim {
                flag: COMPAT_FLAGS[usize::from(j) - 1],
                says,
                clause,
                limits,
            })
        });
        let still = (self.idc == 2 && self.one_picture).then_some(Claim {
            flag: "general_one_picture_only_constraint_flag",
            says: "Main 10 Still Picture",
            clause: "H.265 §A.3.3",
            limits: HevcLimits {
                still: true,
                ..HEVC_MAIN10
            },
        });
        let frames = self.frame_only.then_some(Claim {
            flag: "general_frame_only_constraint_flag",
            says: "frames",
            clause: "H.265 §7.4.4",
            limits: HevcLimits {
                fields: false,
                ..HEVC_ANY
            },
        });
        profiles.into_iter().chain([still, frames]).flatten()
    }

    pub fn judge(&self, sink: &mut Sink<'_>) {
        let Some((name, clause, limits)) = self.base() else {
            let idc = (FactUnit::Sps, "general_profile_idc");
            match self.name {
                _ if self.space != 0 => unjudged(
                    sink,
                    "space",
                    format!("general_profile_space {}", self.space),
                    (FactUnit::Sps, "general_profile_space"),
                ),
                Some(n) if self.idc == 4 => unjudged(sink, "combination", n, idc),
                Some(n) => unjudged(sink, "scope", n, idc),
                None => {
                    let value = format!("general_profile_idc {}", self.idc);
                    unjudged(sink, "unknown", value, idc);
                }
            }
            return;
        };
        if self.level_idc == u8::MAX {
            unjudged(sink, "level", name, (FactUnit::Sps, "general_level_idc"));
        }
        if !self.compatible(self.idc) {
            contradicted(
                sink,
                COMPAT_FLAGS[usize::from(self.idc) - 1],
                name,
                Hit::pictures("flag_zero"),
                "H.265 §7.4.4",
                false,
            );
        }
        let base = (name, clause, &limits);
        report(sink, base, self.claims(), false, |l, hits| {
            self.check(*l, hits);
        });
    }

    fn check(&self, l: HevcLimits, hits: &mut Vec<Hit>) {
        use FactUnit::{Pps, Sps};
        let chroma = |tool| Hit::new(tool, FactId::Chroma, Sps, "chroma_format_idc");
        if self.chroma < l.chroma.0 {
            hits.push(chroma("monochrome"));
        } else if self.chroma > l.chroma.1 {
            hits.push(chroma("chroma").values(chroma_name(self.chroma), chroma_name(l.chroma.1)));
        }
        if self.separate_planes && !l.separate_planes {
            hits.push(Hit::new(
                "separate_planes",
                FactId::Chroma,
                Sps,
                "separate_colour_plane_flag",
            ));
        }
        bit_depth(self.depth.0, self.depth.1, l.depth, hits);
        if self.tiles_and_wavefronts {
            hits.push(Hit::new(
                "tiles_and_wavefronts",
                FactId::Tiles,
                Pps,
                "entropy_coding_sync_enabled_flag",
            ));
        }
        if let Some((w, h)) = self.tile_size {
            for (tool, field, size, min) in [
                ("tile_width", "num_tile_columns_minus1", w, 256u32),
                ("tile_height", "num_tile_rows_minus1", h, 64),
            ] {
                if size < min {
                    hits.push(
                        Hit::new(tool, FactId::Tiles, Pps, field).values(uint(size), uint(min)),
                    );
                }
            }
        }
        if self.chroma_qp_offsets && !l.chroma_qp_offsets {
            hits.push(Hit::new(
                "chroma_qp_offset_list",
                FactId::Profile,
                Pps,
                "chroma_qp_offset_list_enabled_flag",
            ));
        }
        if let Some(n) = self.dpb.filter(|n| l.still && *n > 1) {
            hits.push(
                Hit::new(
                    "dpb_size",
                    FactId::References,
                    Sps,
                    "sps_max_dec_pic_buffering_minus1",
                )
                .values(uint(n), uint(1u8)),
            );
        }
        if self.fields && !l.fields {
            hits.push(Hit::new(
                "field_pictures",
                FactId::Scan,
                Sps,
                "field_seq_flag",
            ));
        }
    }

    /// Image de rang `count` (à partir de 1) dans la séquence.
    pub fn judge_picture(&self, irap: bool, count: u64, sink: &mut Sink<'_>) {
        let Some((name, clause, limits)) = self.base() else {
            return;
        };
        let base = (name, clause, &limits);
        report(sink, base, self.claims(), true, |l, hits| {
            if l.intra && !irap {
                hits.push(Hit::pictures("non_irap_pictures"));
            }
            if l.still && count > 1 {
                hits.push(Hit::pictures("several_pictures"));
            }
        });
    }
}

// --- MPEG-2 (§8.2) -----------------------------------------------------------------------------

const MPEG2_CLAUSE: &str = "H.262 §8.2, table 8-5";

/// Profil jugé, d'après `profile_and_level_indication` (tables 8-2 à 8-4).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mpeg2Profile {
    Simple,
    Main,
    High,
    P422,
}

/// Ce que déclare une séquence MPEG-2.
pub(crate) struct Mpeg2 {
    /// `None` : MPEG-1, sans profil ; rien n'est jugé.
    indication: Option<u8>,
    chroma: u8,
    /// `None` : inconnu (faits seuls).
    frame_rate_ext: Option<(u8, u8)>,
    aspect: Option<u8>,
    frame_rate_code: u8,
    progressive: bool,
}

impl Mpeg2 {
    fn from_facts(indication: u8, f: &VideoFacts) -> Mpeg2 {
        Mpeg2 {
            indication: Some(indication),
            chroma: chroma_idc(f.seq.chroma),
            frame_rate_ext: None,
            aspect: None,
            frame_rate_code: 0,
            progressive: false,
        }
    }

    pub fn new(seq: &ma_mpeg2v::Sequence) -> Mpeg2 {
        Mpeg2 {
            indication: seq.profile_and_level,
            chroma: seq.chroma_format.unwrap_or(1),
            frame_rate_ext: Some(seq.frame_rate_ext),
            aspect: Some(seq.aspect_ratio_information),
            frame_rate_code: seq.frame_rate_code,
            progressive: seq.progressive_sequence == Some(true),
        }
    }

    fn profile(&self) -> Option<(Mpeg2Profile, &'static str)> {
        let v = self.indication?;
        Some(match (v, v >> 4) {
            (0x82 | 0x85, _) => (Mpeg2Profile::P422, "4:2:2"),
            (_, 1) => (Mpeg2Profile::High, "High"),
            (_, 4) => (Mpeg2Profile::Main, "Main"),
            (_, 5) => (Mpeg2Profile::Simple, "Simple"),
            _ => return None,
        })
    }

    pub fn judge(&self, sink: &mut Sink<'_>) {
        let Some(v) = self.indication else {
            return;
        };
        if self.profile().is_none() {
            let field = (FactUnit::SequenceExtension, "profile_and_level_indication");
            let name = match (v, v >> 4) {
                (_, 2) => Some("Spatially Scalable"),
                (_, 3) => Some("SNR Scalable"),
                (0x8A | 0x8B | 0x8D | 0x8E, _) => Some("Multi-view"),
                _ => None,
            };
            if let Some(n) = name {
                unjudged(sink, "scope", n, field);
            } else {
                let value = format!("profile_and_level_indication 0x{v:02X}");
                unjudged(sink, "unknown", value, field);
            }
            return;
        }
        self.report(sink, false, |p, hits| {
            let max = match p {
                Mpeg2Profile::Simple | Mpeg2Profile::Main => 1,
                Mpeg2Profile::High | Mpeg2Profile::P422 => 2,
            };
            let ext = FactUnit::SequenceExtension;
            if self.chroma > max {
                hits.push(
                    Hit::new("chroma", FactId::Chroma, ext, "chroma_format")
                        .values(chroma_name(self.chroma), chroma_name(max)),
                );
            }
            if let Some((n, d)) = self.frame_rate_ext.filter(|e| *e != (0, 0)) {
                let field = if n == 0 {
                    "frame_rate_extension_d"
                } else {
                    "frame_rate_extension_n"
                };
                hits.push(
                    Hit::new("frame_rate_extension", FactId::FrameRate, ext, field)
                        .values(text(format!("{n}/{d}")), text("0/0")),
                );
            }
            if self.aspect == Some(4) {
                hits.push(Hit::new(
                    "aspect_ratio",
                    FactId::Aspect,
                    FactUnit::SequenceHeader,
                    "aspect_ratio_information",
                ));
            }
        });
    }

    /// `coding_type` : `picture_coding_type` ; `dc` : `intra_dc_precision` ; `repeat` :
    /// `repeat_first_field`.
    pub fn judge_picture(&self, coding_type: u8, dc: u8, repeat: bool, sink: &mut Sink<'_>) {
        let ext = FactUnit::PictureExtension;
        self.report(sink, true, |p, hits| {
            let low = matches!(p, Mpeg2Profile::Simple | Mpeg2Profile::Main);
            if coding_type == 3 && p == Mpeg2Profile::Simple {
                hits.push(Hit::pictures("b_pictures"));
            }
            if dc == 3 && low {
                hits.push(
                    Hit::new(
                        "intra_dc_precision",
                        FactId::Profile,
                        ext,
                        "intra_dc_precision",
                    )
                    .values(uint(11u8), uint(10u8)),
                );
            }
            // Table 8-7 : 23,976 et 24 Hz ; en séquence progressive, tout sauf 59,94 et 60 Hz.
            let last_forbidden = if self.progressive { 6 } else { 2 };
            if repeat && low && (1..=last_forbidden).contains(&self.frame_rate_code) {
                hits.push(Hit::new(
                    "repeat_first_field",
                    FactId::Profile,
                    ext,
                    "repeat_first_field",
                ));
            }
        });
    }

    /// Extension d'échelonnabilité : de séquence (5), spatiale (9) ou temporelle (10).
    pub fn judge_extension(&self, id: u8, sink: &mut Sink<'_>) {
        self.report(sink, true, |p, hits| {
            let allowed = p == Mpeg2Profile::High && id != 10;
            if matches!(id, 5 | 9 | 10) && !allowed {
                hits.push(Hit::pictures("scalable_extension"));
            }
        });
    }

    fn report(
        &self,
        sink: &mut Sink<'_>,
        per_picture: bool,
        check: impl Fn(Mpeg2Profile, &mut Vec<Hit>),
    ) {
        if let Some((p, name)) = self.profile() {
            let base = (name, MPEG2_CLAUSE, &p);
            report(sink, base, None, per_picture, |p, hits| check(*p, hits));
        }
    }
}
