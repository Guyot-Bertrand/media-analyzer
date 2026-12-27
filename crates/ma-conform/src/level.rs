//! Limites du niveau déclaré (sous-famille `level`), contre les tables de [`crate::tables`].
//!
//! Seul un profil jugé par `vid-profile-*` a des limites : le profil choisit les facteurs de débit.
//!
//! **Cadence.** Celle de H.262 est celle des images affichées, sur laquelle la norme définit la
//! cadence d'échantillons : elle se juge sur les paramètres seuls. En H.264 et en HEVC, la VUI ne
//! donne qu'un pas d'horloge, dont l'écart entre deux images peut valoir plusieurs (film dans un
//! signal à 60 Hz, cadence variable, image à répéter) : une cadence déclarée trop haute n'est une
//! faute que si les temps de décodage la confirment ([`RUN`] intervalles de suite). Sans aucun
//! temps (ES brut), H.264 est jugé si `fixed_frame_rate_flag` = 1 et si l'image n'est pas à
//! répéter ; HEVC, qui n'a pas ici d'indication de cadence fixe, ne l'est pas.
//!
//! **Débit mesuré.** Toutes les unités comptent, en-têtes, SEI et bourrage compris : c'est le
//! débit que borne un HRD **NAL**, comparé donc à la limite NAL, jamais à la limite VCL, plus
//! basse. Le CPB laisse un flux conforme la dépasser un instant : c'est un avertissement.
//!
//! Non vérifié : `MinCR`, nombre de vecteurs par paire de macroblocs, slices par image H.264 (table
//! A-4), niveaux H.264 où l'entrelacé est interdit, `f_code` de H.262, limites HEVC de segments et
//! de tuiles plus basses que celles de la table A.8, qui dépendent du temps de retrait du CPB.

use std::collections::VecDeque;

use ma_core::facts::{DeclaredRate, FactId, FactSource, FactUnit, HrdRate, VideoFacts};
use ma_core::{Codec, Param, Ratio, SlidingMax};

use crate::log::{Detail, Sink, text, uint};
use crate::profile::{self, unjudged};
use crate::tables::{h264_limits, h265_cpb_factors, h265_limits, mpeg2_limits};
use crate::{AuInput, ConfRule, rule};

/// Intervalles de suite qui confirment une cadence.
const RUN: usize = 16;
/// Écart admis sur leur durée totale, en 90 kHz (2 ms) : arrondis des horodatages.
const SLACK: u64 = 180;

/// Cadence déclarée au-delà de la limite.
struct Fast {
    /// `macroblocks`, `samples` ou `frame_rate`.
    what: &'static str,
    /// Macroblocs ou échantillons par image ; 1 pour `frame_rate`.
    per_picture: u64,
    /// Par seconde, dans l'unité de `per_picture`.
    limit: u64,
    declared: Ratio,
    level: &'static str,
    clause: &'static str,
    field: Option<FactSource>,
}

impl Fast {
    /// `what` dépasse-t-il `limit` à `rate` images par seconde ?
    fn over(per_picture: u64, limit: u64, rate: Ratio) -> bool {
        u128::from(per_picture) * u128::from(rate.num) > u128::from(limit) * u128::from(rate.den)
    }

    /// `measured` : cadence lue dans les temps de décodage.
    fn detail(&self, measured: Option<Ratio>) -> Detail {
        // Un pas d'horloge bien plus court que les images n'est pas leur cadence.
        let off = |m: &Ratio| {
            u128::from(self.declared.num) * u128::from(m.den) * 20
                > u128::from(m.num) * u128::from(self.declared.den) * 21
        };
        let (source, rate) = match measured.filter(off) {
            Some(m) => {
                let whole = (u64::from(m.num) + u64::from(m.den) / 2) / u64::from(m.den);
                let num = u32::try_from(whole).unwrap_or(u32::MAX);
                ("measured", Ratio { num, den: 1 })
            }
            None => ("declared", self.declared),
        };
        let value = u128::from(self.per_picture) * u128::from(rate.num) / u128::from(rate.den);
        let shown = if rate.den == 1 {
            rate.num.to_string()
        } else {
            format!("{}/{}", rate.num, rate.den)
        };
        Detail {
            fact: Some(FactId::FrameRate),
            field: self.field,
            values: vec![
                text(self.what),
                text(source),
                text(shown),
                uint(u64::try_from(value).unwrap_or(u64::MAX)),
                uint(self.limit),
                text(self.level),
                text(self.clause),
            ],
        }
    }
}

/// Cadence à confirmer par le flux.
struct Claim {
    fast: Fast,
    /// Jugée sans aucun temps de décodage.
    fixed: bool,
    /// Derniers temps de décodage, sans coupure : au plus `RUN` + 1.
    run: VecDeque<i64>,
    /// Access units lues, et une au moins datée.
    read: bool,
    dated: bool,
}

impl Claim {
    /// Cadence mesurée si elle dépasse sûrement la limite.
    fn confirmed(&mut self, au: &AuInput<'_>) -> Option<Ratio> {
        self.read = true;
        if au.discontinuity {
            self.run.clear();
        }
        let dts = au.dts?;
        self.dated = true;
        if self.run.back().is_some_and(|last| dts <= *last) {
            self.run.clear();
        }
        self.run.push_back(dts);
        if self.run.len() <= RUN {
            return None;
        }
        let first = self.run.pop_front()?;
        let ticks = dts.checked_sub(first).and_then(|t| u64::try_from(t).ok())?;
        let pictures = 90_000 * RUN as u64;
        let slowest = Ratio::reduced(pictures, ticks.checked_add(SLACK)?)?;
        Fast::over(self.fast.per_picture, self.fast.limit, slowest)
            .then(|| Ratio::reduced(pictures, ticks))
            .flatten()
    }
}

/// D'où viennent les instants du débit mesuré.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Clock {
    Dts,
    /// Aucun temps : la cadence déclarée.
    Rate,
}

/// Plus grand débit mesuré de la séquence.
struct Best {
    bps: u64,
    idx: u32,
    /// DTS, ou temps écoulé depuis la 1re image de la séquence, en 90 kHz.
    at: i64,
    clock: Clock,
}

/// Débit mesuré d'une séquence, repris après chaque coupure.
struct Measure {
    limit: u64,
    /// `NAL` ou `VBV`.
    kind: &'static str,
    who: Who,
    clause: &'static str,
    rate: Option<Ratio>,
    window: SlidingMax,
    /// Temps de la 1re image depuis la coupure, dernier temps écoulé.
    base: Option<(Clock, i64)>,
    last: u64,
    /// Images de la séquence.
    pictures: u64,
    best: Option<Best>,
}

impl Measure {
    fn restart(&mut self, clock: Clock, base: i64) {
        self.window = SlidingMax::new(90_000);
        self.base = Some((clock, base));
        self.last = 0;
    }

    fn picture(&mut self, au: &AuInput<'_>) {
        let rank = self.pictures;
        self.pictures += 1;
        if au.discontinuity {
            self.base = None;
        }
        let (clock, now) = match (au.dts, self.base) {
            (Some(dts), _) => (Clock::Dts, dts),
            // Seconde trame, ou image sans temps parmi d'autres : avec la précédente.
            (None, Some((Clock::Dts, base))) => {
                (Clock::Dts, base.saturating_add_unsigned(self.last))
            }
            (None, _) => {
                let Some(r) = self.rate.filter(|r| r.num != 0) else {
                    return;
                };
                let ticks = u128::from(rank) * 90_000 * u128::from(r.den) / u128::from(r.num);
                (Clock::Rate, i64::try_from(ticks).unwrap_or(i64::MAX))
            }
        };
        let elapsed = match self.base {
            Some((c, base)) if c == clock => now
                .checked_sub(base)
                .and_then(|t| u64::try_from(t).ok())
                .filter(|t| *t >= self.last),
            _ => None,
        };
        if let Some(t) = elapsed {
            self.last = t;
        } else {
            self.restart(clock, now);
        }
        let size = u32::try_from(au.bytes.len()).unwrap_or(u32::MAX);
        self.window.push(self.last, size);
        let bps = self.window.max_bps();
        if self.best.as_ref().is_none_or(|b| bps > b.bps) {
            let start = self.base.map_or(0, |(_, b)| b);
            let at = start.saturating_add_unsigned(self.window.max_at().unwrap_or(0));
            self.best = Some(Best {
                bps,
                idx: au.decode_idx,
                at,
                clock,
            });
        }
    }
}

/// Profil, tier et niveau cités par les messages de débit.
#[derive(Clone)]
struct Who {
    profile: String,
    tier: &'static str,
    level: &'static str,
}

impl Who {
    fn params(&self, clause: &'static str) -> [Param; 4] {
        [
            text(self.profile.as_str()),
            text(self.tier),
            text(self.level),
            text(clause),
        ]
    }
}

/// Règles de niveau d'une piste ; l'état est celui de la séquence en cours.
#[derive(Default)]
pub(crate) struct Level {
    sequence: u32,
    first: u32,
    claim: Option<Claim>,
    measure: Option<Measure>,
    /// HEVC : `MaxSliceSegmentsPerPicture`, niveau.
    pub segments: Option<(u32, &'static str)>,
}

impl Level {
    /// Juge les paramètres d'une nouvelle séquence, dont l'image `sink.idx` est la première.
    pub fn open(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        *self = Level {
            sequence: sink.log.sequence(),
            first: sink.idx,
            ..Level::default()
        };
        if !profile::is_judged(f) {
            return;
        }
        match f.codec() {
            Codec::H264 => self.avc(f, sink),
            Codec::Hevc => self.hevc(f, sink),
            Codec::Mpeg2 => self.mpeg2(f, sink),
        }
    }

    pub fn picture(&mut self, au: &AuInput<'_>, sink: &mut Sink<'_>) {
        if let Some(m) = &mut self.measure {
            m.picture(au);
        }
        if let Some(c) = &mut self.claim
            && let Some(rate) = c.confirmed(au)
        {
            let at = (self.sequence, self.first);
            sink.raise(at, &rule::LEVEL_RATE, "", false, || {
                c.fast.detail(Some(rate))
            });
            self.claim = None;
        }
    }

    /// Fin de la séquence : son plus grand débit, et la cadence d'un flux sans temps.
    pub fn close(&mut self, sink: &mut Sink<'_>) {
        if let Some(c) = self.claim.take()
            && c.fixed
            && c.read
            && !c.dated
        {
            let at = (self.sequence, self.first);
            sink.raise(at, &rule::LEVEL_RATE, "", false, || c.fast.detail(None));
        }
        if let Some(m) = self.measure.take()
            && let Some(best) = m.best.as_ref().filter(|b| b.bps > m.limit)
        {
            let at = (self.sequence, best.idx);
            sink.raise(at, &rule::LEVEL_MEASURED_RATE, "", false, || {
                let clock = match best.clock {
                    Clock::Dts => "dts",
                    Clock::Rate => "rate",
                };
                let mut values = vec![
                    uint(best.bps),
                    uint(m.limit),
                    text(m.kind),
                    Param::Int(best.at.div_euclid(90)),
                    text(clock),
                ];
                values.extend(m.who.params(m.clause));
                Detail {
                    fact: Some(FactId::Bitrate),
                    field: None,
                    values,
                }
            });
        }
    }

    fn measure(
        &mut self,
        f: &VideoFacts,
        kind: &'static str,
        limit: u64,
        who: &Who,
        clause: &'static str,
    ) {
        self.measure = Some(Measure {
            limit,
            kind,
            who: who.clone(),
            clause,
            // H.264 sans cadence fixe : un pas d'horloge, pas la cadence.
            rate: f
                .picture_rate
                .filter(|_| f.codec() != Codec::H264 || f.fixed_rate == Some(true)),
            window: SlidingMax::new(90_000),
            base: None,
            last: 0,
            pictures: 0,
            best: None,
        });
    }

    // --- H.264 (§A.3) --------------------------------------------------------------------------

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // une clause, une fonction
    fn avc(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        let (Some(p), Some(level)) = (f.profile, f.level) else {
            return;
        };
        let set3 = p.compat & 0x10 != 0;
        let Some(l) = h264_limits(level.idc, set3, p.idc) else {
            let value = format!("level_idc {}", level.idc);
            unjudged(sink, "level_unknown", value, (FactUnit::Sps, "level_idc"));
            return;
        };
        let low = matches!(p.idc, 66 | 77 | 88);
        let clause = if low {
            "H.264 §A.3.1"
        } else {
            "H.264 §A.3.2"
        };
        let (w, h) = (f.seq.coded_width / 16, f.seq.coded_height / 16);
        let mbs = u64::from(w) * u64::from(h);
        let side = (8 * u64::from(l.max_fs)).isqrt();
        size(
            f,
            sink,
            [
                ("macroblocks", mbs, u64::from(l.max_fs)),
                ("width", u64::from(f.seq.coded_width), side * 16),
                ("height", u64::from(f.seq.coded_height), side * 16),
            ],
            l.level,
            clause,
        );
        // fR : 1/172 s par image, 1/300 s dès le niveau 6.
        let per_second = if level.idc >= 60 { 300 } else { 172 };
        self.claim = f
            .picture_rate
            .and_then(|r| {
                fast(
                    f,
                    ("macroblocks", mbs, u64::from(l.max_mbps)),
                    per_second,
                    r,
                )
            })
            .map(|fast| {
                // pic_struct 5 à 8 (table D-1) : trame ou image à répéter.
                let repeated = matches!(f.pic_struct, Some(5..=8));
                claim(
                    fast,
                    l.level,
                    clause,
                    f.fixed_rate == Some(true) && !repeated,
                )
            });

        let frames = (u64::from(l.max_dpb_mbs).checked_div(mbs)).map_or(16, |n| n.min(16));
        let refs = f.references.max_ref_frames.map(u64::from);
        let dpb = f.references.dpb.map(u64::from);
        for (value, field, clause) in [
            (dpb, "max_dec_frame_buffering", clause),
            // Sans restriction déclarée, le nombre de références borne le DPB par défaut.
            (refs, "max_num_ref_frames", "H.264 §7.4.2.1.1"),
        ] {
            dpb_size(sink, value, frames, field, l.level, clause);
        }
        if let Some(n) = f.log2_max_mv_vertical {
            // En quarts d'échantillon.
            let reach = 1u64 << n.min(40);
            if reach > 4 * u64::from(l.max_vmv_r) {
                sink.put(&rule::LEVEL_MV, "", false, || Detail {
                    fact: Some(FactId::Level),
                    field: sps("log2_max_mv_length_vertical"),
                    values: vec![
                        uint(reach / 4),
                        uint(l.max_vmv_r),
                        text(l.level),
                        text(clause),
                    ],
                });
            }
        }

        let who = Who {
            profile: name(f),
            tier: "none",
            level: l.level,
        };
        let clause = if low {
            clause
        } else {
            "H.264 §A.3.3, table A-2"
        };
        let scaled = |v: u32, factor: u32| u64::from(v) * u64::from(factor);
        if let Some(DeclaredRate::Hrd { nal, vcl }) = &f.bit_rate {
            for (kind, rates, factor) in [("NAL", nal, l.nal_factor), ("VCL", vcl, l.vcl_factor)] {
                let limits = [scaled(l.max_br, factor), scaled(l.max_cpb, factor)];
                // Débit et taille tenus par la même entrée (§A.3.1 i et j, §A.3.3 g et h).
                hrd(f, sink, (kind, rates), limits, true, &who, [clause; 2]);
            }
        }
        self.measure(f, "NAL", scaled(l.max_br, l.nal_factor), &who, clause);
    }

    // --- HEVC (§A.4) ---------------------------------------------------------------------------

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // une clause, une fonction
    fn hevc(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        const GENERAL: &str = "H.265 §A.4.1, table A.8";
        const VIDEO: &str = "H.265 §A.4.2, table A.9";
        let (Some(p), Some(level)) = (f.profile, f.level) else {
            return;
        };
        let high = level.high_tier == Some(true);
        let Some(l) = h265_limits(level.idc, high) else {
            // 8.5 : aucune limite, dit avec le profil.
            if level.idc != u8::MAX {
                let value = format!("general_level_idc {}", level.idc);
                let field = (FactUnit::Sps, "general_level_idc");
                unjudged(sink, "level_unknown", value, field);
            }
            return;
        };
        if l.max_br.is_none() {
            profile::forbidden_tier(sink, l.level);
        }
        let (w, h) = (u64::from(f.seq.coded_width), u64::from(f.seq.coded_height));
        let max = u64::from(l.max_luma_ps);
        let side = (8 * max).isqrt();
        size(
            f,
            sink,
            [
                ("samples", w * h, max),
                ("width", w, side),
                ("height", h, side),
            ],
            l.level,
            GENERAL,
        );
        // MaxDpbSize, équation A-2 ; maxDpbPicBuf vaut 6 dans tous les profils jugés.
        let frames = if w * h <= max >> 2 {
            16
        } else if w * h <= max >> 1 {
            12
        } else if w * h <= (3 * max) >> 2 {
            8
        } else {
            6
        };
        dpb_size(
            sink,
            f.references.dpb.map(u64::from),
            frames,
            "sps_max_dec_pic_buffering_minus1",
            l.level,
            "H.265 §A.4.2",
        );
        if let Some(t) = f.tiles {
            for (what, value, limit, field) in [
                (
                    "columns",
                    t.columns,
                    l.max_tile_cols,
                    "num_tile_columns_minus1",
                ),
                ("rows", t.rows, l.max_tile_rows, "num_tile_rows_minus1"),
            ] {
                if value > limit {
                    sink.put(&rule::LEVEL_TILES, what, false, || Detail {
                        fact: Some(FactId::Tiles),
                        field: Some(FactSource {
                            unit: FactUnit::Pps,
                            field,
                        }),
                        values: vec![
                            text(what),
                            uint(value),
                            uint(limit),
                            text(l.level),
                            text(GENERAL),
                        ],
                    });
                }
            }
        }
        if let Some(ctb) = f.seq.ctb_size.filter(|c| level.idc >= 150 && *c < 32) {
            sink.put(&rule::LEVEL_CTB, "", false, || Detail {
                fact: Some(FactId::Level),
                field: sps("log2_diff_max_min_luma_coding_block_size"),
                values: vec![uint(ctb), text(l.level), text("H.265 §A.4.1")],
            });
        }

        let name = name(f);
        // §A.4.2 : cadence, segments et débit ne limitent que les profils vidéo, pas ceux d'image
        // fixe (Main 10 Still Picture : general_one_picture_only_constraint_flag).
        let still = p.idc == 3
            || name.ends_with(" Still Picture")
            || (p.idc == 2 && p.constraints & 0b10 != 0);
        if !still {
            // fR : 1/300 s, 1/960 s dans le tier High dès le niveau 7.
            let per_second = if high && level.idc >= 210 { 960 } else { 300 };
            self.claim = f
                .picture_rate
                .and_then(|r| fast(f, ("samples", w * h, l.max_luma_sr), per_second, r))
                .map(|fast| claim(fast, l.level, VIDEO, false));
            self.segments = Some((l.max_slice_segments, l.level));
        }
        let Some((vcl_factor, nal_factor)) = h265_cpb_factors(&name) else {
            return;
        };
        // HbrFactor : 1 en Main et Main 10, sinon 2 − general_lower_bit_rate_constraint_flag.
        let hbr = if p.idc == 4 && p.constraints & 1 == 0 {
            2
        } else {
            1
        };
        let who = Who {
            profile: name,
            tier: if high { "High" } else { "Main" },
            level: l.level,
        };
        let (Some(max_br), Some(max_cpb)) = (l.max_br, l.max_cpb) else {
            return;
        };
        let rate = |factor: u32| u64::from(max_br) * u64::from(factor) * hbr;
        if let Some(DeclaredRate::Hrd { nal, vcl }) = &f.bit_rate {
            for (kind, rates, factor) in [("NAL", nal, nal_factor), ("VCL", vcl, vcl_factor)] {
                let br = if still { u64::MAX } else { rate(factor) };
                let limits = [br, u64::from(max_cpb) * u64::from(factor)];
                // Débit et taille : chacun par une entrée au moins, pas forcément la même.
                hrd(
                    f,
                    sink,
                    (kind, rates),
                    limits,
                    false,
                    &who,
                    [VIDEO, GENERAL],
                );
            }
        }
        if !still {
            self.measure(f, "NAL", rate(nal_factor), &who, VIDEO);
        }
    }

    // --- MPEG-2 (§8.5) -------------------------------------------------------------------------

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // une clause, une fonction
    fn mpeg2(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        let Some(level) = f.level else {
            return;
        };
        let chroma = if f.seq.chroma == ma_core::Chroma::C420 {
            1
        } else {
            2
        };
        let Some(l) = mpeg2_limits(level.idc, chroma) else {
            let value = format!("profile_and_level_indication 0x{:02X}", level.idc);
            let field = (FactUnit::SequenceExtension, "profile_and_level_indication");
            unjudged(sink, "level_unknown", value, field);
            return;
        };
        let (w, h) = (u64::from(f.seq.width), u64::from(f.seq.height));
        let at_25 = f.picture_rate.is_none_or(|r| r.num == 25 * r.den);
        let (height, clause) = if at_25 || h > u64::from(l.max_height) {
            (
                ("height", h, u64::from(l.max_height)),
                "H.262 §8.5, table 8-11",
            )
        } else {
            let limit = u64::from(l.max_height_not_25);
            (("height_not_25", h, limit), "H.262 §8.2.1")
        };
        let width = ("width", w, u64::from(l.max_width));
        let clause = if width.1 > width.2 {
            "H.262 §8.5, table 8-11"
        } else {
            clause
        };
        size(f, sink, [width, height, height], l.name, clause);
        let samples = u64::from(f.seq.coded_width) * u64::from(f.seq.coded_height);
        let what = ("samples", samples, u64::from(l.max_sample_rate));
        if let Some(mut over) = f
            .picture_rate
            .and_then(|r| fast(f, what, l.max_frame_rate, r))
        {
            over.level = l.name;
            over.clause = if over.what == "samples" {
                "H.262 §8.5, table 8-12"
            } else {
                "H.262 §8.5, table 8-11"
            };
            sink.put(&rule::LEVEL_RATE, "", false, || over.detail(None));
        }
        let who = Who {
            profile: name(f),
            tier: "none",
            level: l.name,
        };
        let clauses = ["H.262 §8.5, table 8-13", "H.262 §8.5, table 8-14"];
        if let Some(DeclaredRate::Vbv { bit_rate, buffer }) = f.bit_rate {
            let declared = [HrdRate {
                bit_rate,
                cpb_size: buffer,
                cbr: false,
            }];
            let limits = [u64::from(l.max_bit_rate), u64::from(l.max_vbv)];
            hrd(f, sink, ("VBV", &declared), limits, false, &who, clauses);
        }
        self.measure(f, "VBV", u64::from(l.max_bit_rate), &who, clauses[0]);
    }
}

fn name(f: &VideoFacts) -> String {
    profile::name_of(f.seq.profile).unwrap_or("").to_owned()
}

#[allow(clippy::unnecessary_wraps)] // champ d'un constat
fn sps(field: &'static str) -> Option<FactSource> {
    Some(FactSource {
        unit: FactUnit::Sps,
        field,
    })
}

/// Taille de l'image : le premier dépassement de `checks` (quoi, valeur, limite) fait le message.
fn size(
    f: &VideoFacts,
    sink: &mut Sink<'_>,
    checks: [(&'static str, u64, u64); 3],
    level: &'static str,
    clause: &'static str,
) {
    let Some((what, value, limit)) = checks.into_iter().find(|c| c.1 > c.2) else {
        return;
    };
    // MPEG-2 : la limite porte sur la taille déclarée ; ailleurs, sur la taille codée.
    let (w, h) = if f.codec() == Codec::Mpeg2 {
        (f.seq.width, f.seq.height)
    } else {
        (f.seq.coded_width, f.seq.coded_height)
    };
    sink.put(&rule::LEVEL_SIZE, "", false, || Detail {
        fact: Some(FactId::Size),
        field: f.source(FactId::Size),
        values: vec![
            text(what),
            uint(w),
            uint(h),
            uint(value),
            uint(limit),
            text(level),
            text(clause),
        ],
    });
}

/// Cadence déclarée `rate` au-delà de `limit` unités, ou de `pictures` images, par seconde.
fn fast(
    f: &VideoFacts,
    (what, per_picture, limit): (&'static str, u64, u64),
    pictures: u32,
    rate: Ratio,
) -> Option<Fast> {
    let (what, per_picture, limit) = [
        (what, per_picture, limit),
        ("frame_rate", 1, u64::from(pictures)),
    ]
    .into_iter()
    .find(|c| Fast::over(c.1, c.2, rate))?;
    Some(Fast {
        what,
        per_picture,
        limit,
        declared: rate,
        level: "",
        clause: "",
        field: f.source(FactId::FrameRate),
    })
}

#[allow(clippy::needless_pass_by_value)] // fausse alerte de `..over`
fn claim(over: Fast, level: &'static str, clause: &'static str, fixed: bool) -> Claim {
    Claim {
        fast: Fast {
            level,
            clause,
            ..over
        },
        fixed,
        run: VecDeque::with_capacity(RUN + 1),
        read: false,
        dated: false,
    }
}

/// Taille du DPB ou nombre de références, en images : un message, pour le premier en faute.
fn dpb_size(
    sink: &mut Sink<'_>,
    value: Option<u64>,
    limit: u64,
    field: &'static str,
    level: &'static str,
    clause: &'static str,
) {
    if let Some(n) = value.filter(|n| *n > limit) {
        sink.put(&rule::LEVEL_DPB, "", false, || Detail {
            fact: Some(FactId::References),
            field: sps(field),
            values: vec![text(field), uint(n), uint(limit), text(level), text(clause)],
        });
    }
}

/// Débit et tampon déclarés : `limits` (débit, taille) tenues par au moins une entrée, la même
/// pour les deux si `together`. Le message cite l'entrée la plus proche de la limite.
fn hrd(
    f: &VideoFacts,
    sink: &mut Sink<'_>,
    (kind, rates): (&'static str, &[HrdRate]),
    [max_rate, max_size]: [u64; 2],
    together: bool,
    who: &Who,
    clauses: [&'static str; 2],
) {
    let unit = f.source(FactId::Bitrate).map(|s| s.unit);
    let mut put = |rule: &'static ConfRule, value: u64, limit: u64, field, clause| {
        sink.put(rule, kind, false, || {
            let mut values = vec![text(kind), uint(value), uint(limit)];
            values.extend(who.params(clause));
            Detail {
                fact: Some(FactId::Bitrate),
                field: unit.map(|unit| FactSource { unit, field }),
                values,
            }
        });
    };
    let (rate_field, size_field) = if kind == "VBV" {
        ("bit_rate_value", "vbv_buffer_size_value")
    } else {
        ("bit_rate_value_minus1", "cpb_size_value_minus1")
    };
    let Some(rate) = rates.iter().map(|r| r.bit_rate).min() else {
        return;
    };
    if rate > max_rate {
        put(
            &rule::LEVEL_HRD_RATE,
            rate,
            max_rate,
            rate_field,
            clauses[0],
        );
    }
    // Un débit trop haut partout ne change pas le jugement des tailles.
    let candidates = |r: &&HrdRate| !together || rate > max_rate || r.bit_rate <= max_rate;
    let size = rates.iter().filter(candidates).map(|r| r.cpb_size).min();
    if let Some(size) = size.filter(|s| *s > max_size) {
        put(&rule::LEVEL_HRD_CPB, size, max_size, size_field, clauses[1]);
    }
}
