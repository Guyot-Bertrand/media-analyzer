//! Ordre de sortie (sous-famille `output`) : POC des images H.264 et HEVC, `temporal_reference` en
//! MPEG-2.
//!
//! **H.264 et HEVC.** Chaque image est comparée aux [`WINDOW`] précédentes du même **ordre de POC** :
//! une IDR, une BLA, une CRA qui suit une fin de séquence, une image à MMCO 5 en ouvre un autre. Les
//! PTS ne sont pas comparés d'un ordre à l'autre : un raccord de flux, conforme, s'y place.
//!
//! **Quand un POC est sûr.** Ses bits de poids fort se déduisent de l'image de référence précédente.
//! Au début d'une capture, après une perte, une image illisible ou un saut des horodatages, rien n'est
//! jugé avant l'image suivante qui sert de repère à ce calcul ; à partir d'elle, les POC sont exacts
//! à une constante près. Ce calcul est fait par la lecture de l'ordre des unités, sur les en-têtes
//! qu'elle lit déjà ([`Picture::poc`]) ; ici, on lui dit quand repartir. Après une perte, les jeux de paramètres doivent aussi être revenus, dans le
//! flux ou par [`crate::Checker::parameters`] : une image lue avec un SPS périmé aurait un faux POC.
//! Les images qui les attendent en vain sont dites par [`crate::Checker::unjudged`].
//!
//! Un flux SVC ou MVC n'est pas jugé, comme pour l'ordre des unités.

use std::collections::VecDeque;

use ma_core::Codec;
use ma_core::Param;
use ma_core::facts::{FactId, FactSource, FactUnit, VideoFacts};

use crate::log::{Detail, Sink, text, uint};
use crate::{AuInput, ConfRule, SubFamily, Why, rule};

/// Images gardées. Le DPB en a 16 au plus : un réordonnancement ne porte pas plus loin.
const WINDOW: usize = 32;

/// Écart de temps entre deux images qui se suivent en décodage, en 90 kHz (10 s) : au-delà, la base
/// de temps a changé.
const JUMP: i64 = 900_000;

/// 1er octet d'une RPU Dolby Vision, après l'en-tête de NAL. Aucune norme publique ne le donne ;
/// `FFmpeg` (`dovi_rpudec.c`) l'exige aussi.
pub(crate) const RPU_PREFIX: u8 = 0x19;

/// Image codée (ou trame) lue dans une entrée.
#[allow(clippy::struct_excessive_bools)] // propriétés indépendantes de l'image
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Picture {
    /// POC ; `None` : un jeu de paramètres est illisible.
    pub poc: Option<i32>,
    /// Ouvre un ordre de POC.
    pub opens: bool,
    /// MMCO 5 : l'image compte ensuite pour un POC de 0 (H.264 §8.2.1).
    pub zeroed: bool,
    /// Sert de repère au POC des suivantes.
    pub anchor: bool,
    /// RASL d'une IRAP sans image avant elle : ni décodée, ni affichée (H.265 §8.1.3).
    pub skipped: bool,
    /// `PicOutputFlag`.
    pub output: bool,
    /// Trame : est-ce celle du bas, et `frame_num`.
    pub field: Option<(bool, u32)>,
    pub idr: bool,
    /// H.264 : POC d'une IDR.
    pub idr_poc: Option<i32>,
}

/// Début de l'image d'une entrée (1re trame d'une paire) : ce qui en fait un point d'accès.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // faits indépendants
pub(crate) struct Start {
    /// Type de sa 1re slice.
    pub nal: u8,
    /// Toutes ses slices lues sont de type I.
    pub intra: bool,
    /// Jeux de paramètres reçus dans la même access unit, avant l'image ; H.264 : `vps` est vrai.
    pub vps: bool,
    pub sps: bool,
    pub pps: bool,
    /// HEVC : `preferred_transfer_characteristics`, lu si `order::Hevc::transfers`.
    pub alternative: Option<u8>,
}

/// Ce que les règles du flux retiennent d'une entrée.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // faits indépendants
pub(crate) struct Entry {
    pub pictures: Vec<Picture>,
    /// SPS et PPS reçus.
    pub sets: [bool; 2],
    /// Une image n'a pu être comprise, ou le flux n'est pas jugé.
    pub broken: bool,
    /// Le flux porte des couches SVC ou des vues MVC : ses images ne sont plus jugées ; `broken` aussi.
    pub layered: bool,
    /// Fin de séquence ou de flux après la dernière image.
    pub ended: bool,
    /// Unité du type des métadonnées Dolby Vision (RPU) : 28 en H.264, 62 en HEVC. La norme laisse
    /// ces types à qui veut.
    pub rpu: bool,
    /// Une de ces unités commence comme une RPU ([`RPU_PREFIX`]).
    pub dolby: bool,
    /// Image ou trame à répéter ; H.264 : lu seulement si `order::Avc::timing`.
    pub repeats: bool,
    /// Access units commencées dans l'entrée.
    pub units: u32,
    /// H.264 et HEVC : la 1re d'entre elles, si son début est lu.
    pub start: Option<Start>,
    /// Une access unit dont le début est sûr n'a pas d'AUD.
    pub no_aud: bool,
    /// Le début des access units n'est pas sûr (SVC, MVC, ordre des slices libre).
    pub unsure: bool,
}

/// Image affichée ou décodée, gardée pour la comparaison.
#[derive(Debug, Clone, Copy)]
struct Seen {
    idx: u32,
    poc: i32,
    pts: Option<i64>,
    output: bool,
}

/// Différence de deux temps modulo 2^33 (un PTS de TS boucle toutes les 26,5 h).
pub(crate) fn elapsed(from: i64, to: i64) -> i64 {
    let d = to.wrapping_sub(from) & ((1 << 33) - 1);
    if d >= 1 << 32 { d - (1 << 33) } else { d }
}

/// Saut de la base de temps : annoncé, ou le temps de décodage recule, ou avance de plus de
/// [`JUMP`].
#[derive(Debug, Default)]
pub(crate) struct TimeBase {
    /// Temps de la dernière image datée ; vrai : un DTS.
    last: Option<(bool, i64)>,
}

impl TimeBase {
    pub fn jumps(&mut self, au: &AuInput<'_>) -> bool {
        if au.new_time_base {
            self.last = au.dts.map(|t| (true, t)).or(au.pts.map(|t| (false, t)));
            return true;
        }
        let now = match (au.dts, au.pts) {
            (Some(t), _) => (true, t),
            (None, Some(t)) => (false, t),
            (None, None) => return false,
        };
        match self.last.replace(now) {
            Some((true, last)) if now.0 => !(0..=JUMP).contains(&elapsed(last, now.1)),
            Some((_, last)) => elapsed(last, now.1).abs() > JUMP,
            None => false,
        }
    }
}

/// Ordre de sortie H.264 et HEVC.
#[allow(clippy::struct_excessive_bools)] // états indépendants
pub(crate) struct Output {
    codec: Codec,
    time: TimeBase,
    /// SPS et PPS à recevoir de nouveau avant de juger.
    missing: [bool; 2],
    /// SPS et PPS donnés hors du flux depuis la dernière entrée.
    given: [bool; 2],
    /// Le flux porte des SPS ou des PPS : une perte a pu en emporter.
    in_band: bool,
    /// Des images de la séquence n'ont pas été jugées, faute de ces jeux.
    waited: bool,
    /// Des images de la séquence sont d'un flux à couches ou à vues.
    layered: bool,
    /// Un repère a été lu : les POC sont comparables.
    anchored: bool,
    /// Dernières images du même ordre, dans l'ordre de décodage.
    seen: VecDeque<Seen>,
    /// Trame seule qui attend sa seconde.
    field: Option<(bool, u32)>,
    /// `max_num_reorder_frames` ou `sps_max_num_reorder_pics`.
    max_reorder: Option<u32>,
    /// Ce qui a été lu et comparé dans la séquence.
    pairs: Pairs,
}

/// Comparaisons faites dans une séquence : une règle qui n'a rien comparé n'est pas tenue.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)] // comparaisons indépendantes
struct Pairs {
    /// Une image a été lue ; une image à afficher, datée.
    read: bool,
    dated: bool,
    /// Deux images du même ordre ; deux images à afficher ; deux PTS différents.
    poc: bool,
    shown: bool,
    pts: bool,
    /// Une image n'a pas pu être suivie, ou comparée à celles d'avant : illisible, base de temps rompue,
    /// jeux perdus.
    missed: bool,
}

impl Output {
    /// `None` : MPEG-2, sans POC (voir [`Display`]).
    pub fn new(codec: Codec) -> Option<Output> {
        (codec != Codec::Mpeg2).then(|| Output {
            codec,
            time: TimeBase::default(),
            missing: [false; 2],
            given: [false; 2],
            in_band: false,
            waited: false,
            layered: false,
            anchored: false,
            seen: VecDeque::new(),
            field: None,
            max_reorder: None,
            pairs: Pairs::default(),
        })
    }

    /// Jeu de paramètres hors du flux (NAL sans code de début) ; il vaut réception.
    pub fn parameter(&mut self, nal: &[u8]) {
        let set = match (self.codec, nal.first()) {
            (Codec::H264, Some(b)) => (b & 0x1F).checked_sub(7),
            (Codec::Hevc, Some(b)) => (b >> 1 & 0x3F).checked_sub(33),
            _ => None,
        };
        if let Some(n @ 0..=1) = set {
            self.missing[usize::from(n)] = false;
            self.given[usize::from(n)] = true;
        }
    }

    pub fn open(&mut self, facts: &VideoFacts) {
        self.max_reorder = facts.output.max_reorder;
    }

    /// Fin de la séquence `sequence` : dit les règles que des jeux jamais revenus ont fait taire, celles
    /// qui n'avaient rien à comparer (flux tout IDR, séquence d'une image) et celles qui n'ont pas pu.
    pub fn close(&mut self, sequence: u32, sink: &mut Sink<'_>) {
        const RULES: [&ConfRule; 4] = [
            &rule::OUTPUT_IDR_POC,
            &rule::OUTPUT_DUPLICATE_POC,
            &rule::OUTPUT_REORDER,
            &rule::OUTPUT_PTS_ORDER,
        ];
        let waited = std::mem::take(&mut self.waited);
        let pairs = std::mem::take(&mut self.pairs);
        if std::mem::take(&mut self.layered) {
            for rule in RULES {
                sink.log.not_judged(sequence, rule, Why::Boundaries);
            }
            return;
        }
        if !waited || self.missing == [false; 2] {
            for (rule, idle) in [
                (&rule::OUTPUT_DUPLICATE_POC, pairs.read && !pairs.poc),
                (
                    &rule::OUTPUT_REORDER,
                    pairs.read && !pairs.shown && self.max_reorder.is_some(),
                ),
                // Sans aucun PTS (flux brut), la règle est sans objet.
                (&rule::OUTPUT_PTS_ORDER, pairs.dated && !pairs.pts),
            ] {
                if idle {
                    // Deux images du même ordre, affichées et datées : seuls leurs PTS manquent à la règle.
                    let equal = rule.def.id == rule::OUTPUT_PTS_ORDER.def.id && pairs.shown;
                    let why = if pairs.missed || equal {
                        Why::Uncomparable
                    } else {
                        Why::NotCompared
                    };
                    sink.log.not_judged(sequence, rule, why);
                }
            }
            return;
        }
        // Le POC d'une IDR HEVC est toujours 0.
        for rule in &RULES[usize::from(self.codec == Codec::Hevc)..] {
            sink.log.not_judged(sequence, rule, Why::SetsLost);
        }
    }

    /// Oublie les images lues ; reprend au prochain repère.
    fn forget(&mut self) {
        self.anchored = false;
        self.seen.clear();
        self.field = None;
    }

    /// Vrai : le calcul des POC doit repartir de zéro à l'entrée suivante, qui n'a plus de repère.
    #[must_use]
    pub fn entry(&mut self, au: &AuInput<'_>, e: &Entry, sink: &mut Sink<'_>) -> bool {
        if !sink.log.has(SubFamily::Output) {
            return false;
        }
        if self.time.jumps(au) {
            self.forget();
        }
        let given = std::mem::take(&mut self.given);
        self.in_band |= e.sets != [false; 2];
        self.layered |= e.layered;
        if sink.quiet {
            // Des jeux donnés juste avant valent, sauf si l'entrée abîmée a pu en porter d'autres.
            self.missing = given.map(|g| self.in_band || !g);
            self.forget();
            return true;
        }
        for (missing, got) in self.missing.iter_mut().zip(e.sets) {
            *missing &= !got;
        }
        if e.pictures.is_empty() && !e.broken {
            return false;
        }
        self.waited |= self.missing != [false; 2];
        let first = !std::mem::replace(&mut self.pairs.read, true);
        let one = match e.pictures[..] {
            _ if e.broken || self.missing != [false; 2] => None,
            [p] => Some(p),
            [a, b] if is_pair(a, b) => Some(Picture {
                poc: a.poc.zip(b.poc).map(|(a, b)| a.min(b)),
                opens: a.opens || b.opens,
                zeroed: a.zeroed || b.zeroed,
                field: None,
                ..a
            }),
            _ => None,
        };
        let Some(p) = one else {
            self.pairs.missed = true;
            self.forget();
            return true;
        };
        // Elle ne se compare à rien sans ouvrir un ordre : les images d'avant ont été oubliées.
        self.pairs.missed |= p.poc.is_none() || !(first || p.opens) && self.seen.is_empty();
        Self::judge_idr(&e.pictures, sink);
        match p.poc {
            Some(poc) if !p.skipped => self.picture(au, p, poc, sink),
            Some(_) => {}
            None => self.forget(),
        }
        if e.ended {
            // Une CRA qui suit repart de `PicOrderCntMsb` = 0, et ouvre un ordre comme une IDR.
            self.forget();
        }
        e.ended || p.poc.is_none()
    }

    fn judge_idr(pictures: &[Picture], sink: &mut Sink<'_>) {
        let found = pictures.iter().find_map(|p| p.idr_poc.filter(|v| *v != 0));
        if let Some(poc) = found {
            sink.picture(&rule::OUTPUT_IDR_POC, "", || {
                detail(None, vec![int(poc), text("H.264 §8.2.1")])
            });
        }
    }

    fn picture(&mut self, au: &AuInput<'_>, p: Picture, poc: i32, sink: &mut Sink<'_>) {
        if p.opens {
            self.forget();
        }
        // Seconde trame dans sa propre entrée : la même image que la précédente.
        if let (Some(first), Some(second)) = (self.field.take(), p.field)
            && !p.opens
            && first.0 != second.0
            && first.1 == second.1
            && let Some(last) = self.seen.back_mut()
        {
            last.poc = last.poc.min(poc);
            return;
        }
        if !(self.anchored || p.anchor || p.opens) {
            return;
        }
        self.anchored = true;
        // Après un MMCO 5, `frame_num` compte pour 0 (§7.4.3).
        self.field = p.field.map(|(b, n)| (b, if p.zeroed { 0 } else { n }));
        let mut new = Seen {
            idx: au.decode_idx,
            poc: if p.zeroed { 0 } else { poc },
            pts: au.pts,
            output: p.output,
        };
        self.pairs.poc |= !self.seen.is_empty();
        if self.duplicate(new, sink) {
            // Son POC est faux : il ne dit plus son rang d'affichage.
            new.output = false;
        }
        self.compare(&mut new, sink);
        if self.seen.len() == WINDOW {
            self.seen.pop_front();
        }
        self.seen.push_back(new);
    }

    fn duplicate(&self, new: Seen, sink: &mut Sink<'_>) -> bool {
        let Some(old) = self.seen.iter().find(|s| s.poc == new.poc) else {
            return false;
        };
        sink.picture(&rule::OUTPUT_DUPLICATE_POC, "", || {
            let clause = if self.codec == Codec::H264 {
                "H.264 §8.2.1"
            } else {
                "H.265 §8.3.1"
            };
            detail(None, vec![int(new.poc), uint(old.idx), text(clause)])
        });
        true
    }

    /// Réordonnancement et PTS de `new`, contre les images décodées avant elle.
    fn compare(&mut self, new: &mut Seen, sink: &mut Sink<'_>) {
        let avc = self.codec == Codec::H264;
        if !new.output {
            return;
        }
        let shown = || self.seen.iter().filter(|s| s.output);
        self.pairs.shown |= shown().next().is_some();
        let after = shown().filter(|s| s.poc > new.poc).count();
        if let Some(max) = self.max_reorder
            && u32::try_from(after).is_ok_and(|n| n > max)
        {
            sink.picture(&rule::OUTPUT_REORDER, "", || {
                let (name, clause) = if avc {
                    ("max_num_reorder_frames", "H.264 §E.2.1")
                } else {
                    ("sps_max_num_reorder_pics", "H.265 §7.4.3.2.1")
                };
                let field = FactSource {
                    unit: FactUnit::Sps,
                    field: name,
                };
                let values = vec![uint(after as u64), uint(max), text(name), text(clause)];
                detail(Some(field), values)
            });
        }
        let Some(pts) = new.pts else {
            return;
        };
        self.pairs.dated = true;
        self.pairs.pts |= shown().any(|s| s.pts.is_some_and(|t| t != pts));
        let swapped = |s: &Seen| {
            let d = s.pts.map_or(0, |t| elapsed(t, pts));
            s.output && ((new.poc > s.poc && d < 0) || (new.poc < s.poc && d > 0))
        };
        let (mut against, mut nearest) = (0, None);
        for (n, s) in self.seen.iter().enumerate().filter(|(_, s)| swapped(s)) {
            against += 1;
            let gap = s.poc.abs_diff(new.poc);
            if nearest.is_none_or(|(_, least)| gap < least) {
                nearest = Some((n, gap));
            }
        }
        let old = nearest.and_then(|(n, _)| self.seen.get_mut(n));
        if let Some((old, old_pts)) = old.and_then(|s| s.pts.map(|t| (s, t))) {
            sink.picture(&rule::OUTPUT_PTS_ORDER, "", || {
                let clause = if avc {
                    "H.264 §C.4.5.3"
                } else {
                    "H.265 §C.5.2.4"
                };
                detail(
                    None,
                    vec![
                        int(new.poc),
                        Param::Int(pts),
                        uint(old.idx),
                        int(old.poc),
                        Param::Int(old_pts),
                        text(clause),
                    ],
                )
            });
            // Une image en faute ne met pas en cause celles qui la suivent. En désaccord avec plusieurs,
            // c'est la nouvelle ; avec une seule, l'une ou l'autre.
            new.pts = None;
            if against == 1 {
                old.pts = None;
            }
        }
    }
}

fn detail(field: Option<FactSource>, values: Vec<Param>) -> Detail {
    Detail {
        fact: Some(FactId::OutputOrder),
        field,
        values,
    }
}

fn int(n: i32) -> Param {
    Param::Int(n.into())
}

/// Les deux trames d'une image (H.264 §3.36, §3.37), que l'une ou les deux servent de référence.
fn is_pair(a: Picture, b: Picture) -> bool {
    match (a.field, b.field) {
        (Some((first, before)), Some((second, after))) => {
            first != second && !b.idr && (before == after || (a.zeroed && after == 0))
        }
        _ => false,
    }
}

/// POC d'une IDR H.264, dont le calcul repart de zéro (§8.2.1) ; `None` si l'en-tête n'est pas lu
/// jusque-là.
pub(crate) fn idr_poc(sps: &ma_h264::Sps, h: &ma_h264::SliceHeader) -> Option<i32> {
    if h.stage < ma_h264::Stage::Picture {
        return None;
    }
    // Une 1re image vue n'a pas de poids fort : une IDR vierge avant elle le rend applicable.
    let mut state = ma_h264::PocState::default();
    state.next(sps, 5, 1, &ma_h264::SliceHeader::default());
    Some(state.next(sps, 5, 1, h).value())
}

// --- MPEG-2 ------------------------------------------------------------------------------------

/// Image MPEG-2 dont le rang d'affichage est connu.
#[derive(Debug, Clone, Copy)]
struct Shown {
    sequence: u32,
    idx: u32,
    temporal_reference: u16,
    /// Rang de son GOP.
    gop: u64,
}

/// Ordre d'affichage MPEG-2 : une image B s'affiche dès son décodage, une image I ou P quand la
/// suivante de ces types arrive (H.262 §6.1.1.11). `temporal_reference` y avance de 1 à chaque image,
/// et repart de 0 après un en-tête de GOP (§6.3.9).
///
/// `low_delay` = 1 : non jugé, une image trop grosse y fait sauter des valeurs. Les images B lues avant
/// toute image I ou P ne le sont pas non plus : l'image qui les suit à l'affichage a pu manquer. La
/// dernière image I ou P du flux ne l'est jamais : ses images B ont pu être coupées.
#[derive(Debug, Default)]
pub(crate) struct Display {
    time: TimeBase,
    gop: u64,
    /// Dernière image I ou P, pas encore affichée.
    held: Option<Shown>,
    last: Option<Shown>,
    /// 1re trame qui attend la seconde : `picture_structure`, `temporal_reference`.
    field: Option<(u8, u16)>,
    /// Dans la séquence : images lues ; deux ont été comparées.
    pictures: u32,
    compared: bool,
    /// L'entrée en cours n'a pas encore donné d'image ; une entrée n'en a pas donné de sûre.
    pending: bool,
    missed: bool,
}

impl Display {
    /// Rien de ce qui précède ne se compare à ce qui suit.
    pub fn forget(&mut self) {
        self.held = None;
        self.last = None;
        self.field = None;
    }

    /// Fin de la séquence `sequence`.
    pub fn close(&mut self, sequence: u32, sink: &mut Sink<'_>) {
        let compared = std::mem::take(&mut self.compared);
        let pictures = std::mem::take(&mut self.pictures);
        let missed = std::mem::take(&mut self.pending) | std::mem::take(&mut self.missed);
        let why = match pictures {
            _ if compared => return,
            0 if !missed => return,
            1 if !missed => Why::NotCompared,
            _ => Why::Uncomparable,
        };
        let rule = &rule::OUTPUT_MPEG2_TEMPORAL_REFERENCE;
        sink.log.not_judged(sequence, rule, why);
    }

    /// Image d'une séquence à `low_delay` : la règle n'y vaut pas ([`crate::judges`]).
    pub fn low_delay(&mut self) {
        self.pending = false;
        self.forget();
    }

    pub fn time(&mut self, au: &AuInput<'_>) {
        self.missed |= std::mem::replace(&mut self.pending, true);
        if self.time.jumps(au) {
            self.forget();
        }
    }

    pub fn gop(&mut self) {
        self.gop += 1;
        self.field = None;
    }

    pub fn picture(
        &mut self,
        (temporal_reference, coding_type): (u16, u8),
        structure: u8,
        sink: &mut Sink<'_>,
    ) {
        self.pending = false;
        if sink.quiet {
            self.missed = true;
            self.forget();
            return;
        }
        let first = self.field.take();
        if matches!(structure, 1 | 2) {
            if first.is_some_and(|(s, t)| s != structure && t == temporal_reference) {
                return;
            }
            self.field = Some((structure, temporal_reference));
        }
        self.pictures = self.pictures.saturating_add(1);
        let new = Shown {
            sequence: sink.log.sequence(),
            idx: sink.idx,
            temporal_reference,
            gop: self.gop,
        };
        match coding_type {
            1 | 2 => {
                if let Some(shown) = self.held.replace(new) {
                    self.show(shown, sink);
                }
            }
            3 if self.held.is_some() => self.show(new, sink),
            3 => {}
            _ => self.forget(),
        }
    }

    fn show(&mut self, new: Shown, sink: &mut Sink<'_>) {
        let Some(old) = self.last.replace(new) else {
            return;
        };
        self.compared = true;
        let (after, expected) = if old.gop == new.gop {
            ("picture", (old.temporal_reference + 1) % 1024)
        } else {
            ("gop", 0)
        };
        if new.temporal_reference == expected {
            return;
        }
        // L'image suivante n'est pas en faute pour s'écarter d'une valeur fausse.
        self.last = None;
        let at = (new.sequence, new.idx);
        sink.raise(at, &rule::OUTPUT_MPEG2_TEMPORAL_REFERENCE, "", true, || {
            detail(
                None,
                vec![
                    uint(new.temporal_reference),
                    uint(expected),
                    text(after),
                    uint(old.idx),
                    text("H.262 §6.3.9"),
                ],
            )
        });
    }
}
