//! Limites du niveau déclaré (sous-famille `level`), contre les tables de [`crate::tables`].
//!
//! Seul un profil jugé par `vid-profile-*` a des limites : le profil choisit les facteurs de débit.
//!
//! **Cadence.** Celle de H.262 est celle des images affichées, sur laquelle la norme définit la
//! cadence d'échantillons : elle se juge sur les paramètres seuls. En H.264 et en HEVC, la VUI ne
//! donne qu'un pas d'horloge, dont l'écart entre deux images peut valoir plusieurs (film dans un
//! signal à 60 Hz, cadence variable, image à répéter) : une cadence déclarée trop haute n'est une
//! faute que si le flux la confirme, et une cadence déclarée qui tient l'est quand même si le flux va plus
//! vite : les temps de décodage jugent, en moyenne sur toute une suite sans coupure d'au moins
//! [`SUSTAINED`], et de plus de 2 % : une gigue ou une rafale d'horodatages n'accuse pas un flux au
//! ras de la limite. Sans aucun temps (ES brut), H.264 est jugé si `fixed_frame_rate_flag` = 1 et si
//! aucune image n'est à répéter ; HEVC, qui n'a pas ici d'indication de cadence fixe, ne l'est pas.
//!
//! **Débit mesuré.** Toutes les unités comptent, en-têtes, SEI et bourrage compris : c'est le
//! débit que borne un HRD **NAL**, comparé donc à la limite NAL, jamais à la limite VCL, plus
//! basse. Le CPB laisse un flux conforme la dépasser un instant : c'est un avertissement. Sans aucun
//! temps, la cadence déclarée date les images aux mêmes conditions que ci-dessus. Une image sans
//! temps parmi d'autres datées (plusieurs par PES) n'a pas d'instant connu : elle coupe la mesure.
//!
//! La fenêtre d'une seconde compte des images entières : à une cadence ni entière ni en 1000/1001
//! (12,5 images/s : 13 images, soit 1,04 s), elle surestime le débit d'une fraction d'image.
//!
//! Ce qui n'a pas pu être jugé est dit par [`crate::Checker::unjudged`].
//!
//! Non vérifié : `MinCR`, nombre de vecteurs par paire de macroblocs, slices par image et
//! `MinLumaBiPredSize` de H.264 (tables A-4 et A-5), `f_code` de H.262, limites HEVC de segments et de
//! tuiles plus basses que celles de la table A.8, qui dépendent du temps de retrait du CPB.

use ma_core::facts::{
    DeclaredRate, FactId, FactSource, FactUnit, HrdRate, PictureCoding, ProfileFact, VideoFacts,
};
use ma_core::{Codec, Param, Ratio, SlidingMax};

use crate::log::{Detail, Measured, Sink, text, uint};
use crate::profile::{self, unjudged};
use crate::tables::{h264_limits, h265_cpb_factors, h265_limits, mpeg2_limits};
use crate::{AuInput, ConfRule, RULES, SubFamily, Why, rule};

/// Durée d'une suite d'images sans coupure qui prouve sa cadence moyenne, en 90 kHz (5 s).
const SUSTAINED: u64 = 450_000;
/// Dépassement prouvé : plus de 2 %.
const PROOF: (u128, u128) = (51, 50);
/// Écart ignoré : un millième. Une fenêtre d'une seconde compte des images entières (30 images à
/// 29,97 par seconde durent 1,001 s), et les horodatages sont arrondis.
const ROUNDING: (u128, u128) = (1_001, 1_000);

/// Images par seconde, en fraction non réduite.
#[derive(Clone, Copy)]
struct Rate {
    num: u128,
    den: u128,
}

impl From<Ratio> for Rate {
    fn from(r: Ratio) -> Rate {
        Rate {
            num: r.num.into(),
            den: r.den.into(),
        }
    }
}

/// Limite par seconde.
#[derive(Clone, Copy)]
struct Check {
    /// `macroblocks`, `samples` ou `frame_rate`.
    what: &'static str,
    /// Macroblocs ou échantillons par image ; 1 pour `frame_rate`.
    per_picture: u64,
    /// Par seconde, dans l'unité de `per_picture`.
    limit: u64,
}

impl Check {
    /// `rate` dépasse-t-elle la limite multipliée par `margin` ?
    fn over(&self, rate: Rate, margin: (u128, u128)) -> bool {
        u128::from(self.per_picture) * rate.num * margin.1
            > u128::from(self.limit) * rate.den * margin.0
    }
}

/// Cadence déclarée, et les limites qu'elle doit tenir.
struct Fast {
    checks: [Check; 2],
    declared: Ratio,
    level: &'static str,
    clause: &'static str,
    field: Option<FactSource>,
}

impl Fast {
    fn new(
        f: &VideoFacts,
        checks: [Check; 2],
        level: &'static str,
        clause: &'static str,
    ) -> Option<Fast> {
        Some(Fast {
            checks,
            declared: f.picture_rate?,
            level,
            clause,
            field: f.source(FactId::FrameRate),
        })
    }

    /// La limite que la cadence déclarée dépasse.
    fn declared_over(&self) -> Option<Check> {
        self.over(self.declared.into(), (1, 1))
    }

    fn over(&self, rate: Rate, margin: (u128, u128)) -> Option<Check> {
        self.checks.into_iter().find(|c| c.over(rate, margin))
    }

    /// `check` : la limite dépassée ; `measured` : cadence lue dans les temps de décodage.
    fn detail(&self, check: Check, measured: Option<Rate>) -> Detail {
        // Un pas d'horloge bien plus court que les images n'est pas leur cadence ; une cadence qui tient la
        // limite n'est pas celle qui la dépasse.
        let holds = self.declared_over().is_none();
        let off = |m: &Rate| {
            holds
                || u128::from(self.declared.num) * m.den * 20
                    > m.num * u128::from(self.declared.den) * 21
        };
        let whole = |n: u128| u64::try_from(n).unwrap_or(u64::MAX);
        let (source, shown, frac, rate) = if let Some(m) = measured.filter(off) {
            let tenths = whole((m.num * 10 + m.den / 2) / m.den);
            ("measured", (tenths / 10).to_string(), tenths % 10, m)
        } else {
            let Ratio { num, den } = self.declared;
            let shown = if den == 1 {
                num.to_string()
            } else {
                format!("{num}/{den}")
            };
            ("declared", shown, 0, self.declared.into())
        };
        let value = u128::from(check.per_picture) * rate.num / rate.den;
        Detail {
            fact: Some(FactId::FrameRate),
            field: self.field,
            values: vec![
                text(check.what),
                text(source),
                text(shown),
                uint(frac),
                uint(whole(value)),
                uint(check.limit),
                text(self.level),
                text(self.clause),
            ],
        }
    }
}

/// Suite d'images sans coupure, d'un temps de décodage à un autre.
struct Run {
    first: i64,
    last: i64,
    /// Trames de `first` (exclue) à `last`, deux par image entière : leur nombre est sûr, même si
    /// certaines n'ont pas de temps.
    fields: u64,
    /// Trames lues depuis `last`.
    pending: u64,
}

/// Cadence à mesurer sur le flux.
#[allow(clippy::struct_excessive_bools)] // faits indépendants
struct Claim {
    fast: Fast,
    /// Sans aucun temps, la cadence déclarée est celle des images.
    fixed: bool,
    run: Option<Run>,
    /// Trames lues, et une au moins datée.
    read: u64,
    dated: bool,
    /// Une suite assez longue a été jugée ; une a dépassé la limite de trop peu ; cadence trop haute.
    judged: bool,
    margin: bool,
    found: Option<(Check, Rate)>,
}

impl Claim {
    fn new(fast: Fast, fixed: bool) -> Claim {
        Claim {
            fast,
            fixed,
            run: None,
            read: 0,
            dated: false,
            judged: false,
            margin: false,
            found: None,
        }
    }

    /// `fields` : 1 pour une trame seule, 2 pour une image.
    fn picture(&mut self, au: &AuInput<'_>, fields: u64) {
        self.read += fields;
        if au.discontinuity || au.new_time_base {
            self.end_run();
        }
        let Some(dts) = au.dts else {
            if let Some(r) = &mut self.run {
                r.pending += fields;
            }
            return;
        };
        self.dated = true;
        match &mut self.run {
            Some(r) if dts == r.last => r.pending += fields,
            Some(r) if dts > r.last => {
                r.fields += r.pending + fields;
                (r.last, r.pending) = (dts, 0);
            }
            _ => {
                self.end_run();
                self.run = Some(Run {
                    first: dts,
                    last: dts,
                    fields: 0,
                    pending: 0,
                });
            }
        }
    }

    fn end_run(&mut self) {
        let Some(r) = self.run.take() else {
            return;
        };
        let ticks = r.last.abs_diff(r.first);
        if ticks >= SUSTAINED {
            self.judge(Rate {
                num: 90_000 * u128::from(r.fields),
                den: 2 * u128::from(ticks),
            });
        }
    }

    fn judge(&mut self, rate: Rate) {
        self.judged = true;
        if let Some(check) = self.fast.over(rate, PROOF) {
            self.found.get_or_insert((check, rate));
        } else {
            self.margin |= self.fast.over(rate, ROUNDING).is_some();
        }
    }

    /// Fin de la séquence ; `repeats` : une image à répéter y a été vue.
    fn close(mut self, sequence: u32, first: u32, repeats: bool, sink: &mut Sink<'_>) {
        self.end_run();
        let sure = self.fixed && !repeats;
        if !self.dated && sure {
            let r = Rate::from(self.fast.declared);
            if u128::from(self.read) * r.den * 90_000 >= 2 * u128::from(SUSTAINED) * r.num {
                self.judge(r);
            }
        }
        let why = if let Some((check, rate)) = self.found {
            sink.raise((sequence, first), &rule::LEVEL_RATE, "", false, || {
                self.fast.detail(check, self.dated.then_some(rate))
            });
            return;
        } else if self.fast.declared_over().is_none() {
            // La déclaration tient, et rien ne prouve le contraire.
            return;
        } else if self.margin {
            Why::Margin
        } else if self.judged {
            return;
        } else if self.read > 0 && !self.dated && !sure {
            Why::NoClock
        } else {
            Why::TooShort
        };
        sink.log.not_judged(sequence, &rule::LEVEL_RATE, why);
    }
}

/// Plus grand débit mesuré de la séquence.
struct Best {
    bps: u64,
    idx: u32,
    /// DTS, ou temps écoulé depuis la 1re image de la séquence, en 90 kHz.
    at: i64,
}

/// Débit mesuré d'une séquence, repris après chaque coupure.
struct Measure {
    /// `None` : inconnue, ou aucune ne s'applique ; le débit n'est que mesuré.
    limit: Option<u64>,
    /// `NAL` ou `VBV`.
    kind: &'static str,
    who: Who,
    clause: &'static str,
    /// Cadence qui date les images d'un flux sans aucun temps ; `None` : la déclaration n'est pas
    /// sûre.
    rate: Option<Ratio>,
    window: SlidingMax,
    /// Temps de la 1re image depuis la coupure, dernier temps écoulé.
    base: Option<i64>,
    last: u64,
    /// Images de la séquence, et une au moins datée.
    pictures: u64,
    dated: bool,
    /// Des images sans temps parmi d'autres datées.
    unplaced: bool,
    /// Une seconde entière a été mesurée.
    full: bool,
    best: Option<Best>,
}

impl Measure {
    fn picture(&mut self, au: &AuInput<'_>) {
        let rank = self.pictures;
        self.pictures += 1;
        if au.discontinuity || au.new_time_base {
            self.base = None;
        }
        let now = if let Some(dts) = au.dts {
            if !self.dated {
                // Ce que la cadence déclarée a daté jusqu'ici ne compte plus.
                self.dated = true;
                self.unplaced = rank > 0;
                (self.base, self.best, self.full) = (None, None, false);
            }
            dts
        } else if self.dated {
            self.unplaced = true;
            self.base = None;
            return;
        } else {
            let Some(r) = self.rate.filter(|r| r.num != 0) else {
                return;
            };
            let ticks = u128::from(rank) * 90_000 * u128::from(r.den) / u128::from(r.num);
            i64::try_from(ticks).unwrap_or(i64::MAX)
        };
        let elapsed = self
            .base
            .and_then(|base| now.checked_sub(base))
            .and_then(|t| u64::try_from(t).ok())
            .filter(|t| *t >= self.last);
        if elapsed.is_none() {
            self.window = SlidingMax::new(90_000);
            self.base = Some(now);
        }
        self.last = elapsed.unwrap_or(0);
        self.full |= self.last >= 90_000;
        let size = u32::try_from(au.bytes.len()).unwrap_or(u32::MAX);
        self.window.push(self.last, size);
        let bps = self.window.max_bps();
        if self.best.as_ref().is_none_or(|b| bps > b.bps) {
            let start = self.base.unwrap_or(0);
            let at = start.saturating_add_unsigned(self.window.max_at().unwrap_or(0));
            self.best = Some(Best {
                bps,
                idx: au.decode_idx,
                at,
            });
        }
    }

    /// Fin de la séquence ; `repeats` : une image à répéter y a été vue.
    /// `only` : la vidéo n'a pas d'autre séquence.
    fn close(self, sequence: u32, repeats: bool, only: bool, sink: &mut Sink<'_>) {
        let sure = self.dated || (self.rate.is_some() && !repeats);
        let over = |b: &Best| {
            self.limit
                .is_some_and(|l| u128::from(b.bps) * ROUNDING.1 > u128::from(l) * ROUNDING.0)
        };
        // Sur moins d'une seconde, ce n'est pas un débit, sauf pour dire ce qu'il dépasse déjà.
        let best = self
            .best
            .as_ref()
            .filter(|b| sure && (self.full || over(b)));
        if let Some(best) = best {
            sink.log.measure(Measured {
                sequence,
                max_bps: Some(best.bps),
                ..Measured::default()
            });
        }
        let Some(limit) = self.limit else { return };
        let why = if let Some(best) = self.best.filter(|b| sure && over(b)) {
            let at = (sequence, best.idx);
            sink.raise(at, &rule::LEVEL_MEASURED_RATE, "", false, || {
                let mut values = vec![
                    uint(best.bps),
                    uint(limit),
                    text(self.kind),
                    Param::Int(best.at.div_euclid(90)),
                    text(if self.dated { "dts" } else { "rate" }),
                ];
                values.extend(self.who.params(self.clause));
                Detail {
                    fact: Some(FactId::Bitrate),
                    field: None,
                    values,
                }
            });
            return;
        } else if only && self.pictures == 1 {
            // Une seule image n'a pas de débit.
            Why::NotCompared
        } else if self.pictures > 0 && !sure {
            Why::NoClock
        } else if self.full {
            return;
        } else if self.unplaced {
            Why::Unplaced
        } else {
            Why::TooShort
        };
        let rule = &rule::LEVEL_MEASURED_RATE;
        sink.log.not_judged(sequence, rule, why);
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
#[allow(clippy::struct_excessive_bools)] // états indépendants
pub(crate) struct Level {
    sequence: u32,
    first: u32,
    /// Une séquence précède celle en cours.
    several: bool,
    /// Les faits de la séquence ont été donnés.
    opened: bool,
    /// Des images ont été lues sans eux ; oublié dès qu'une séquence s'ouvre.
    alone: bool,
    /// Une image dure plus que la cadence déclarée ne le dit (trame ou image à répéter).
    repeats: bool,
    /// H.264 : une image peut être codée en deux trames, donc une entrée n'en tenir qu'une.
    fields: bool,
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
            several: self.opened,
            opened: true,
            ..Level::default()
        };
        let limits = profile::is_judged(f)
            && match f.codec() {
                Codec::H264 => self.avc(f, sink),
                Codec::Hevc => self.hevc(f, sink),
                Codec::Mpeg2 => self.mpeg2(f, sink),
            };
        if !limits {
            no_limits(f.codec(), self.sequence, sink);
        }
        if self.measure.is_none() {
            let who = Who {
                profile: String::new(),
                tier: "none",
                level: "",
            };
            self.measure(f, "", None, &who, "");
        }
    }

    /// `lone_field` : l'entrée n'a qu'une trame, ou rien ne dit qu'elle a une image entière.
    pub fn picture(&mut self, au: &AuInput<'_>, lone_field: bool) {
        self.alone |= !self.opened;
        if let Some(m) = &mut self.measure {
            m.picture(au);
        }
        if let Some(c) = &mut self.claim {
            c.picture(au, if lone_field && self.fields { 1 } else { 2 });
        }
    }

    /// L'image lue est à répéter (`repeat_first_field`, ou `pic_struct` de 5 à 8).
    pub fn repeated(&mut self) {
        self.repeats = true;
    }

    /// Fin de la séquence : sa cadence, son plus grand débit, et ce qui n'a pas pu être jugé.
    pub fn close(&mut self, sink: &mut Sink<'_>) {
        self.end(false, sink);
    }

    fn end(&mut self, only: bool, sink: &mut Sink<'_>) {
        if let Some(c) = self.claim.take() {
            c.close(self.sequence, self.first, self.repeats, sink);
        }
        if let Some(m) = self.measure.take() {
            m.close(self.sequence, self.repeats, only, sink);
        }
    }

    /// Fin du flux. Des images lues avant la 1re séquence (capture prise en cours de GOP) ne sont
    /// d'aucune ; seules, elles ne disent que l'absence de tout jugement.
    pub fn finish(&mut self, codec: Codec, sink: &mut Sink<'_>) {
        self.end(!self.several, sink);
        if std::mem::take(&mut self.alone) {
            no_limits(codec, self.sequence, sink);
        }
    }

    /// Cadence déclarée, que les temps du flux confirment ou démentent.
    fn claim(
        &mut self,
        f: &VideoFacts,
        checks: [Check; 2],
        (level, clause): (&'static str, &'static str),
        sink: &mut Sink<'_>,
    ) {
        if f.picture_rate.is_none() {
            let rule = &rule::LEVEL_RATE;
            sink.log.not_judged(self.sequence, rule, Why::NoRate);
        }
        self.claim = Fast::new(f, checks, level, clause)
            .map(|fast| Claim::new(fast, f.fixed_rate == Some(true)));
    }

    fn measure(
        &mut self,
        f: &VideoFacts,
        kind: &'static str,
        limit: Option<u64>,
        who: &Who,
        clause: &'static str,
    ) {
        self.measure = Some(Measure {
            limit,
            kind,
            who: who.clone(),
            clause,
            // Seule celle de H.262 est toujours la cadence, pas un pas d'horloge.
            rate: f
                .picture_rate
                .filter(|_| f.codec() == Codec::Mpeg2 || f.fixed_rate == Some(true)),
            window: SlidingMax::new(90_000),
            base: None,
            last: 0,
            pictures: 0,
            dated: false,
            unplaced: false,
            full: false,
            best: None,
        });
    }

    // --- H.264 (§A.3) --------------------------------------------------------------------------

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // une clause, une fonction
    /// Rend faux si le profil ou le niveau n'a pas de limites connues.
    fn avc(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) -> bool {
        let (Some(p), Some(level)) = (f.profile, f.level) else {
            return false;
        };
        let set3 = p.compat & 0x10 != 0;
        let Some(l) = h264_limits(level.idc, set3, p.idc) else {
            let value = format!("level_idc {}", level.idc);
            unjudged(sink, "level_unknown", value, (FactUnit::Sps, "level_idc"));
            return false;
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
        let checks = checks(("macroblocks", mbs, u64::from(l.max_mbps)), per_second);
        self.claim(f, checks, (l.level, clause), sink);
        self.fields = f.coding != PictureCoding::Frames;
        // Table D-1.
        self.repeats = matches!(f.pic_struct, Some(5..=8));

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

        if let Some(direct) = f.direct_8x8_inference {
            let table = if p.idc == 88 {
                "H.264 §A.3.3.3, table A-5"
            } else {
                "H.264 §A.3.3.2, table A-4"
            };
            // Baseline n'a jamais d'entrelacé : son profil le dit déjà.
            let interlaced = p.idc != 66 && f.coding != PictureCoding::Frames;
            // Sans images B (`constraint_set5_flag`, `constraint_set0_flag`, tout intra), le mode direct
            // n'existe pas ; Extended l'exige par son profil.
            let b = matches!(p.idc, 77 | 100 | 110 | 122 | 244)
                && p.compat & 0x84 == 0
                && !profile::is_avc_intra(f);
            for (bad, field) in [
                (
                    interlaced && !(21..=41).contains(&level.idc),
                    "frame_mbs_only_flag",
                ),
                (b && !direct && level.idc >= 30, "direct_8x8_inference_flag"),
            ] {
                if bad {
                    sink.put(&rule::LEVEL_CODING, field, false, || Detail {
                        fact: Some(FactId::Level),
                        field: sps(field),
                        values: vec![text(field), text(l.level), text(table)],
                    });
                }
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
        self.measure(f, "NAL", Some(scaled(l.max_br, l.nal_factor)), &who, clause);
        true
    }

    // --- HEVC (§A.4) ---------------------------------------------------------------------------

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // une clause, une fonction
    /// Rend faux si le profil ou le niveau n'a pas de limites connues.
    fn hevc(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) -> bool {
        const GENERAL: &str = "H.265 §A.4.1, table A.8";
        const VIDEO: &str = "H.265 §A.4.2, table A.9";
        let (Some(p), Some(level)) = (f.profile, f.level) else {
            return false;
        };
        let high = level.high_tier == Some(true);
        let Some(l) = h265_limits(level.idc, high) else {
            // 8.5 : aucune limite, dit avec le profil.
            if level.idc != u8::MAX {
                let value = format!("general_level_idc {}", level.idc);
                let field = (FactUnit::Sps, "general_level_idc");
                unjudged(sink, "level_unknown", value, field);
            }
            return false;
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
        let still = is_still(f);
        if !still {
            // fR : 1/300 s, 1/960 s dans le tier High dès le niveau 7.
            let per_second = if high && level.idc >= 210 { 960 } else { 300 };
            let checks = checks(("samples", w * h, l.max_luma_sr), per_second);
            self.claim(f, checks, (l.level, VIDEO), sink);
            self.segments = Some((l.max_slice_segments, l.level));
        }
        let known = h265_cpb_factors(&name).zip(l.max_br).zip(l.max_cpb);
        let Some((((vcl_factor, nal_factor), max_br), max_cpb)) = known else {
            // Le tier High n'a pas de débit sous le niveau 4.
            for rule in [
                &rule::LEVEL_HRD_RATE,
                &rule::LEVEL_HRD_CPB,
                &rule::LEVEL_MEASURED_RATE,
            ] {
                if !still || *rule == rule::LEVEL_HRD_CPB {
                    sink.log.not_judged(self.sequence, rule, Why::NoLimits);
                }
            }
            return true;
        };
        let hbr = u64::from(hbr_factor(&p));
        let who = Who {
            profile: name,
            tier: if high { "High" } else { "Main" },
            level: l.level,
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
            self.measure(f, "NAL", Some(rate(nal_factor)), &who, VIDEO);
        }
        true
    }

    // --- MPEG-2 (§8.5) -------------------------------------------------------------------------

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // une clause, une fonction
    /// Rend faux si le profil ou le niveau n'a pas de limites connues.
    fn mpeg2(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) -> bool {
        let Some(level) = f.level else {
            return false;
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
            return false;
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
        let checks = checks(
            ("samples", samples, u64::from(l.max_sample_rate)),
            l.max_frame_rate,
        );
        let declared = Fast::new(f, checks, l.name, "H.262 §8.5, table 8-11");
        if let Some(mut over) = declared
            && let Some(check) = over.declared_over()
        {
            if check.what == "samples" {
                over.clause = "H.262 §8.5, table 8-12";
            }
            sink.put(&rule::LEVEL_RATE, "", false, || over.detail(check, None));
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
        self.measure(f, "VBV", Some(l.max_bit_rate.into()), &who, clauses[0]);
        true
    }
}

/// Profil HEVC d'image fixe.
pub(crate) fn is_still(f: &VideoFacts) -> bool {
    f.codec() == Codec::Hevc
        && f.profile.is_some_and(|p| {
            p.idc == 3
                || name(f).ends_with(" Still Picture")
                || (p.idc == 2 && p.constraints & 0b10 != 0)
        })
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
    let (which, w, h) = if f.codec() == Codec::Mpeg2 {
        ("declared", f.seq.width, f.seq.height)
    } else {
        ("coded", f.seq.coded_width, f.seq.coded_height)
    };
    sink.put(&rule::LEVEL_SIZE, "", false, || Detail {
        fact: Some(FactId::Size),
        field: f.source(FactId::Size),
        values: vec![
            text(what),
            text(which),
            uint(w),
            uint(h),
            uint(value),
            uint(limit),
            text(level),
            text(clause),
        ],
    });
}

/// Limite d'unités par seconde, puis d'images par seconde.
fn checks((what, per_picture, limit): (&'static str, u64, u64), pictures: u32) -> [Check; 2] {
    [
        Check {
            what,
            per_picture,
            limit,
        },
        Check {
            what: "frame_rate",
            per_picture: 1,
            limit: pictures.into(),
        },
    ]
}

/// Aucune limite connue : aucune des règles de niveau de `codec` n'est jugée.
fn no_limits(codec: Codec, sequence: u32, sink: &mut Sink<'_>) {
    use rule::{LEVEL_CODING, LEVEL_CTB, LEVEL_DPB, LEVEL_MV, LEVEL_SLICES, LEVEL_TILES};
    let other: &[ConfRule] = match codec {
        Codec::H264 => &[LEVEL_TILES, LEVEL_SLICES, LEVEL_CTB],
        Codec::Hevc => &[LEVEL_MV, LEVEL_CODING],
        Codec::Mpeg2 => &[
            LEVEL_DPB,
            LEVEL_MV,
            LEVEL_CODING,
            LEVEL_TILES,
            LEVEL_SLICES,
            LEVEL_CTB,
        ],
    };
    for rule in RULES.iter().filter(|r| r.sub == SubFamily::Level) {
        if !other.contains(rule) {
            sink.log.not_judged(sequence, rule, Why::NoLimits);
        }
    }
}

/// `HbrFactor` (H.265 §A.4.2) : 1 en Main et Main 10, sinon 2 − `general_lower_bit_rate_constraint_flag`.
#[must_use]
pub fn hbr_factor(p: &ProfileFact) -> u32 {
    if p.idc == 4 && p.constraints & 1 == 0 {
        2
    } else {
        1
    }
}

/// Taille du DPB de la séquence, en images, déclarée ou déduite du niveau (H.264 §E.2.1,
/// `max_dec_frame_buffering`) ; `None` : rien de déclaré, et niveau ou profil inconnus.
#[must_use]
pub fn dpb_pictures(f: &VideoFacts) -> Option<u32> {
    if f.codec() != Codec::H264 || f.references.dpb.is_some() {
        return f.references.dpb;
    }
    let (p, level) = (f.profile?, f.level?);
    let set3 = p.compat & 0x10 != 0;
    if set3 && matches!(p.idc, 44 | 86 | 100 | 110 | 122 | 244) {
        return Some(0);
    }
    let l = h264_limits(level.idc, set3, p.idc)?;
    let mbs = (f.seq.coded_width / 16).checked_mul(f.seq.coded_height / 16)?;
    Some(l.max_dpb_mbs.checked_div(mbs)?.min(16))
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
