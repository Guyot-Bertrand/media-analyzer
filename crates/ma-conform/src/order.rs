//! Ordre des unités dans l'access unit (sous-famille `order`), et lecture du flux qu'il partage
//! avec les profils.
//!
//! Une access unit s'ouvre comme dans le découpeur de `ma-es` : H.264 §7.4.1.2.3 (AUD, SPS, PPS,
//! SEI ou NAL 14 à 18 après une slice, ou 1re slice d'une image), H.265 §7.4.2.4.4, H.262
//! §6.1.1. Le découpeur coupe aussi une image HEVC à une unité de tête placée entre deux de ses
//! slices, ce que la norme permet : une slice qui n'est pas la première de l'image **prolonge**
//! alors l'image précédente, sans faute, même dans l'entrée suivante.

use ma_bits::{Fast, Rbsp, rbsp_into};
use ma_es::MAX_PARAM_SET_BYTES;

use crate::log::{Detail, Sink, text, uint};
use crate::output::{self, Entry, Picture, RPU_PREFIX, Start};
use crate::{Why, profile, rule};

/// Octets d'une slice lus au plus : son en-tête (borne du découpeur de `ma-es`).
const MAX_SLICE_BYTES: usize = 1_024;

const AVC_ORDER: &str = "H.264 §7.4.1.2.3";
const HEVC_ORDER: &str = "H.265 §7.4.2.4.4";

/// Désemballe au plus `max` octets de `nal` ; vrai si l'unité est entière.
fn unwrap_nal(nal: &[u8], max: usize, out: &mut Rbsp) -> bool {
    rbsp_into(&nal[..nal.len().min(max)], out);
    nal.len() < max
}

fn nal_name(name: Option<&'static str>, t: u8) -> String {
    name.map_or_else(|| format!("NAL {t}"), str::to_owned)
}

/// Messages d'une SEI (RBSP, en-tête de NAL de `header` octets compris), type et contenu, dans
/// l'ordre (§7.3.2.3.1) ; s'arrête au premier message illisible ou aux bits de fin. Un contenu
/// coupé est rendu vide.
fn sei_messages(rbsp: &[u8], header: usize) -> impl Iterator<Item = (u32, &[u8])> + '_ {
    let mut pos = header;
    std::iter::from_fn(move || {
        if rbsp.get(pos..).is_none_or(|r| r.is_empty() || r == [0x80]) {
            return None;
        }
        let mut coded = || {
            let mut v = 0u32;
            loop {
                let b = *rbsp.get(pos)?;
                pos += 1;
                v = v.saturating_add(u32::from(b));
                if b != 0xFF {
                    return Some(v);
                }
            }
        };
        let (kind, size) = (coded()?, coded()?);
        let end = pos.saturating_add(usize::try_from(size).ok()?);
        let payload = rbsp.get(pos..end).unwrap_or_default();
        pos = end;
        Some((kind, payload))
    })
}

/// Types des messages d'une SEI H.264.
fn sei_types(rbsp: &[u8]) -> impl Iterator<Item = u32> + '_ {
    sei_messages(rbsp, 1).map(|m| m.0)
}

/// Ce que déclarent les jeux de la dernière slice, par PPS : relu au début d'une image si des jeux ont
/// été reçus depuis.
struct Active<T> {
    /// PPS, et ce que lui et son SPS déclarent.
    set: Option<(u32, T)>,
    stale: bool,
}

impl<T> Default for Active<T> {
    fn default() -> Self {
        Active {
            set: None,
            stale: false,
        }
    }
}

impl<T> Active<T> {
    /// Jeux de la slice qui cite le PPS `pps` (`first` : la 1re de son image), et s'ils ont changé.
    fn of(&mut self, pps: u32, first: bool, make: impl FnOnce() -> T) -> (&T, bool) {
        let kept = self
            .set
            .take_if(|(id, _)| *id == pps && !(first && self.stale));
        let changed = kept.is_none();
        self.stale &= !changed;
        let (_, set) = self.set.insert(kept.unwrap_or_else(|| (pps, make())));
        (set, changed)
    }
}

/// Jeu de paramètres absent : son nom et son identifiant.
type Missing = (&'static str, u32);

/// Suivi commun de `vid-order-param-unavailable`. Un jeu n'est réclamé que si tout ce qui a pu
/// l'apporter a été lu : le flux s'ouvre sur une IDR ou une IRAP qui trouve ses jeux, et rien n'a
/// été perdu depuis. Aucune norme n'oblige à répéter un jeu à un point d'accès : après une perte,
/// ou quand la capture commence en cours de route, un point d'accès ne lève donc pas le doute.
#[derive(Default)]
struct Availability {
    /// `None` : aucune slice lue.
    complete: Option<bool>,
}

impl Availability {
    fn found(&mut self, access_point: bool) {
        self.complete.get_or_insert(access_point);
    }

    fn lose(&mut self) {
        self.complete = Some(false);
    }

    fn missing(
        &mut self,
        sink: &mut Sink<'_>,
        (set, id): Missing,
        unit: impl FnOnce() -> String,
        rank: u64,
        clause: &'static str,
    ) {
        if *self.complete.get_or_insert(false) {
            sink.picture(&rule::ORDER_PARAM_UNAVAILABLE, set, || {
                Detail::new(vec![
                    text(set),
                    uint(id),
                    text(unit()),
                    uint(rank),
                    text(clause),
                ])
            });
        }
    }
}

fn misplaced(unit: String, rank: u64, clause: &'static str) -> Detail {
    Detail::new(vec![text(unit), uint(rank), text(clause)])
}

fn bad_aud(sink: &mut Sink<'_>, reason: &'static str, unit: String, rank: u64, clause: &str) {
    sink.picture(&rule::ORDER_AUD, reason, || Detail {
        fact: Some(ma_core::facts::FactId::Delimiters),
        ..Detail::new(vec![text(reason), text(unit), uint(rank), text(clause)])
    });
}

fn after_end(
    sink: &mut Sink<'_>,
    end: &'static str,
    unit: impl FnOnce() -> String,
    rank: u64,
    clause: &'static str,
) {
    sink.picture(&rule::ORDER_END, end, || {
        Detail::new(vec![text(end), text(unit()), uint(rank), text(clause)])
    });
}

// --- H.264 -------------------------------------------------------------------------------------

/// Access unit H.264 en cours de lecture.
#[derive(Default)]
struct AvcAu {
    units: u64,
    /// 1re unité qui appartient sûrement à cette access unit.
    first: Option<u8>,
    aud: bool,
    /// Une slice a été lue.
    vcl: bool,
    sei: u64,
    /// SPS et PPS lus avant l'image.
    sets: [bool; 2],
    /// `sequence` ou `stream`, une fois la fin lue après l'image.
    end: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct Avc {
    cx: ma_h264::Context,
    rbsp: Rbsp,
    au: AvcAu,
    /// Une image a déjà été lue.
    seen: bool,
    /// Le flux porte des unités SVC ou MVC (NAL 14, 15, 20 ou 21). Des unités de couche ou de vue
    /// suivent alors les slices de base, et un NAL 14 précède chacune d'elles (§F.7.4.1.2.3,
    /// §G.7.4.1.2.3) : les limites d'access unit de l'annexe A ne valent plus, ici comme dans
    /// l'index. L'ordre n'est plus jugé, jusqu'à la fin du flux.
    layered: bool,
    sets: Availability,
    /// PPS de la dernière slice, et ce que ses jeux déclarent.
    active: Active<profile::Avc>,
    /// Lire `pic_struct` dans les SEI `pic_timing`.
    pub timing: bool,
    /// Calcul des POC ; remis à zéro quand l'ordre de sortie perd son repère.
    pub poc: ma_h264::PocState,
    /// Entrée en cours, pour l'ordre de sortie et le HDR.
    read: Entry,
}

impl Avc {
    fn name(t: u8) -> String {
        nal_name(ma_h264::nal_unit_name(t), t)
    }

    pub fn parameter(&mut self, nal: &[u8]) {
        let whole = unwrap_nal(nal, MAX_PARAM_SET_BYTES, &mut self.rbsp);
        self.cx.parse(&self.rbsp.data, whole, &mut Fast);
        self.active.stale = true;
    }

    pub fn entry<'a>(
        &mut self,
        units: impl Iterator<Item = &'a [u8]>,
        sink: &mut Sink<'_>,
    ) -> Entry {
        self.au = AvcAu::default();
        if sink.quiet {
            self.sets.lose();
        }
        for u in units {
            self.unit(u, sink);
        }
        let mut read = std::mem::take(&mut self.read);
        read.layered = self.layered;
        read.broken |= self.layered || (self.au.vcl && read.pictures.is_empty());
        read
    }

    /// Fin de la séquence.
    pub fn close(&self, sink: &mut Sink<'_>) {
        if self.layered {
            let sequence = sink.log.sequence();
            sink.log
                .not_judged(sequence, &rule::ORDER_AUD, Why::Boundaries);
        }
    }

    fn unit(&mut self, nal: &[u8], sink: &mut Sink<'_>) {
        let Some(t) = nal.first().map(|b| b & 0x1F) else {
            return;
        };
        // Dans une entrée abîmée, ce type peut être celui d'octets quelconques.
        self.layered |= !sink.quiet && matches!(t, 14 | 15 | 20 | 21);
        let mut header = None;
        let mut opens = match t {
            6..=9 | 14..=18 => true,
            1 | 2 | 5 => {
                unwrap_nal(nal, MAX_SLICE_BYTES, &mut self.rbsp);
                let first_mb = ma_h264::slice_start(&self.rbsp.data).first_mb;
                if t != 2
                    && let ma_h264::Unit::Slice(h) =
                        self.cx.parse(&self.rbsp.data, false, &mut Fast).unit
                {
                    header = Some(h);
                }
                first_mb == Some(0)
                    && header.is_none_or(|h| h.colour_plane_id == 0 && h.redundant_pic_cnt == 0)
            }
            _ => false,
        };
        // Ordre des slices libre : après une fin de séquence, toute slice peut ouvrir l'image
        // suivante.
        opens |= self.au.end == Some("sequence")
            && header.is_some_and(|h| {
                let pps = u8::try_from(h.pps_id).ok().and_then(|i| self.cx.pps(i));
                pps.and_then(|p| self.cx.sps(p.sps_id))
                    .is_none_or(free_slice_order)
            });
        if opens && self.au.vcl {
            self.au = AvcAu::default();
        }
        self.au.units += 1;
        let rank = self.au.units;
        match self.au.end {
            // La fin de séquence suit l'image : seule une slice y est hors de sa place.
            Some("sequence") if !matches!(t, 1..=5 | 19) => {}
            Some(end) => after_end(sink, end, || Self::name(t), rank, AVC_ORDER),
            None => {}
        }
        match t {
            9 => {
                if self.layered {
                    // Ordre non jugé.
                } else if self.au.aud {
                    bad_aud(sink, "repeat", "AUD".to_owned(), rank, AVC_ORDER);
                } else if let Some(first) = self.au.first {
                    bad_aud(sink, "late", Self::name(first), rank, AVC_ORDER);
                }
                self.au.aud = true;
            }
            6 => self.sei(nal, sink),
            7 | 8 => {
                self.read.sets[usize::from(t - 7)] = true;
                self.au.sets[usize::from(t - 7)] = true;
                self.parameter(nal);
            }
            1 | 5 => self.slice(nal[0], header, rank, sink),
            2..=4 => {
                self.au.vcl = true;
                self.seen = true;
                self.read.broken = true;
                if let Some((_, set)) = &self.active.set {
                    set.judge_partition(sink);
                }
            }
            10 if self.au.vcl => self.au.end = self.au.end.or(Some("sequence")),
            11 if self.au.vcl => self.au.end = Some("stream"),
            28 => {
                self.read.rpu = true;
                self.read.dolby |= nal.get(1) == Some(&RPU_PREFIX);
            }
            _ => {}
        }
        self.read.ended |= matches!(t, 10 | 11) && !self.read.pictures.is_empty();
        if opens || matches!(t, 1..=5) {
            self.au.first.get_or_insert(t);
        }
    }

    /// `buffering_period` (type 0) : 1er message de la 1re SEI (§7.4.1.2.3).
    fn sei(&mut self, nal: &[u8], sink: &mut Sink<'_>) {
        self.au.sei += 1;
        let sei = self.au.sei;
        unwrap_nal(nal, MAX_PARAM_SET_BYTES, &mut self.rbsp);
        if self.timing && sei_types(&self.rbsp.data).any(|t| t == 1) {
            self.pic_timing();
        }
        for (message, kind) in (1u64..).zip(sei_types(&self.rbsp.data)) {
            if kind == 0 && (sei, message) != (1, 1) && !self.layered {
                sink.picture(&rule::ORDER_BUFFERING_PERIOD, "", || {
                    Detail::new(vec![uint(sei), uint(message), text(AVC_ORDER)])
                });
            }
        }
    }

    /// `pic_struct` de la SEI lue, avec le SPS de l'image précédente (la 1re image est jugée par
    /// ses faits) : 5 à 8, une trame ou une image à répéter (table D-1).
    fn pic_timing(&mut self) {
        let pps = self.active.set.as_ref().map(|(id, _)| *id);
        let pps = pps.and_then(|id| self.cx.pps(u8::try_from(id).ok()?));
        let sps = pps.map(|p| p.sps_id);
        self.cx.set_sei_sps(sps);
        if let ma_h264::Unit::Sei(i) = self.cx.parse(&self.rbsp.data, false, &mut Fast).unit {
            self.read.repeats |= matches!(i.pic_struct, Some(5..=8));
        }
    }

    fn slice(
        &mut self,
        nal: u8,
        header: Option<ma_h264::SliceHeader>,
        rank: u64,
        sink: &mut Sink<'_>,
    ) {
        let t = nal & 0x1F;
        let first = !std::mem::replace(&mut self.au.vcl, true);
        let seen = std::mem::replace(&mut self.seen, true);
        self.read.broken |= header.is_none();
        let Some(h) = header.filter(|h| h.redundant_pic_cnt == 0) else {
            return;
        };
        let starts = h.first_mb == 0 && h.colour_plane_id == 0;
        let pps = u8::try_from(h.pps_id).ok().and_then(|i| self.cx.pps(i));
        let Some(pps) = pps else {
            self.active.set = None;
            self.read.broken = true;
            let what = ("PPS", h.pps_id);
            let clause = "H.264 §7.4.1.2.1";
            self.sets
                .missing(sink, what, || Self::name(t), rank, clause);
            return;
        };
        let Some(sps) = self.cx.sps(pps.sps_id) else {
            self.active.set = None;
            self.read.broken = true;
            // Au-delà de 31, l'identifiant ne désigne aucun SPS : faute de syntaxe du PPS.
            if usize::from(pps.sps_id) < ma_h264::MAX_SPS {
                let what = ("SPS", u32::from(pps.sps_id));
                let clause = "H.264 §7.4.1.2.1";
                self.sets
                    .missing(sink, what, || Self::name(t), rank, clause);
            }
            return;
        };
        self.sets.found(t == 5);
        let intra = matches!(h.slice_type, 2 | 7);
        if first {
            self.read.units += 1;
            if self.layered || free_slice_order(sps) {
                self.read.unsure = true;
            } else if starts {
                self.read.no_aud |= !self.au.aud;
            }
            if starts && self.read.units == 1 {
                let [sps, pps] = self.au.sets;
                self.read.start = Some(Start {
                    nal: t,
                    intra,
                    vps: true,
                    sps,
                    pps,
                    alternative: None,
                });
            }
        } else if let Some(s) = self.read.start.as_mut().filter(|_| self.read.units == 1) {
            s.intra &= intra;
        }
        if starts {
            let reference = nal >> 5 & 3;
            match avc_picture(sps, t == 5, reference != 0, &h) {
                Some(mut p) => {
                    if sps.core_ok && pps.core_ok {
                        p.poc = Some(self.poc.next(sps, t, reference, &h).value());
                    }
                    self.read.pictures.push(p);
                }
                None => self.read.broken = true,
            }
        }
        if first && seen && h.first_mb != 0 && !self.layered && !free_slice_order(sps) {
            let opener = self.au.first;
            sink.picture(&rule::ORDER_INCOMPLETE_AU, "", || {
                let unit = opener.map_or_else(|| "none".to_owned(), Self::name);
                Detail::new(vec![uint(h.first_mb), text(unit), text(AVC_ORDER)])
            });
        }
        let make = || profile::Avc::new(sps, pps);
        let (set, changed) = self.active.of(h.pps_id, first, make);
        if first || changed {
            set.judge(sink);
        }
        set.judge_slice(t == 5, h.slice_type, sink);
    }
}

/// Image dont `h` est l'en-tête de la 1re slice ; `None` s'il n'est pas lu assez loin (celui d'une
/// image de référence peut finir sur un MMCO 5).
fn avc_picture(
    sps: &ma_h264::Sps,
    idr: bool,
    reference: bool,
    h: &ma_h264::SliceHeader,
) -> Option<Picture> {
    use ma_h264::{PocParams, Stage};
    let needed = if reference && !idr {
        Stage::Full
    } else {
        Stage::Picture
    };
    if h.stage < needed {
        return None;
    }
    Some(Picture {
        poc: None,
        opens: idr || h.has_mmco5,
        zeroed: h.has_mmco5,
        anchor: match sps.poc {
            PocParams::Type0 { .. } => reference,
            // Le cycle des écarts part de l'IDR : son rang est inconnu en cours de séquence.
            PocParams::Type1 { .. } => false,
            PocParams::Type2 => true,
        },
        skipped: false,
        output: true,
        field: h.field_pic.then_some((h.bottom_field, h.frame_num)),
        idr,
        idr_poc: idr.then(|| output::idr_poc(sps, h)).flatten(),
    })
}

/// Ordre des slices libre : Baseline et Extended (§A.2.1, §A.2.3), sauf `constraint_set1_flag`
/// (§A.2.2) ; un profil non jugé est tenu pour libre.
fn free_slice_order(sps: &ma_h264::Sps) -> bool {
    match sps.profile_idc {
        66 | 88 => sps.constraint_flags & 0x40 == 0,
        77 | 100 | 110 | 122 | 244 | 44 => false,
        _ => true,
    }
}

// --- HEVC --------------------------------------------------------------------------------------

/// Access unit HEVC en cours de lecture ; couche 0 seule.
#[derive(Default)]
struct HevcAu {
    units: u64,
    first: Option<u8>,
    /// Rang de l'AUD.
    aud: Option<u64>,
    vcl: bool,
    /// Unité de queue lue avant toute slice : type et rang.
    early: Option<(u8, u64)>,
    /// VPS, SPS et PPS lus avant l'image.
    sets: [bool; 3],
    /// `preferred_transfer_characteristics`, si [`Hevc::transfers`].
    alternative: Option<u8>,
    end: Option<&'static str>,
}

/// Unités de tête restées sans slice à la fin d'une entrée : jugées si une autre entrée suit,
/// intacte.
struct Tail {
    sequence: u32,
    idx: u32,
    first: u8,
    rank: u64,
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // états indépendants
pub(crate) struct Hevc {
    cx: ma_h265::Context,
    rbsp: Rbsp,
    au: HevcAu,
    /// Unités de tête lues après une slice : l'image suivante, ou la suite de la même.
    next: Option<HevcAu>,
    tail: Option<Tail>,
    seen: bool,
    sets: Availability,
    active: Active<profile::Hevc>,
    /// Images de la séquence.
    pictures: u64,
    /// `MaxSliceSegmentsPerPicture` et niveau de la séquence, s'ils s'appliquent.
    max_segments: Option<(u32, &'static str)>,
    segments: Option<Segments>,
    /// Entrée en cours, pour l'ordre de sortie et le HDR.
    read: Entry,
    /// Type de la dernière image commencée.
    picture_type: u8,
    /// Une image a été lue depuis le début du flux ou la dernière fin de séquence.
    running: bool,
    /// Les RASL de la dernière IRAP ne sont pas décodées (`NoRaslOutputFlag` = 1, §8.1.3).
    skip_rasl: bool,
    /// Lire le transfert préféré dans les SEI.
    pub transfers: bool,
    /// Calcul des POC ; remis à zéro quand l'ordre de sortie perd son repère.
    pub poc: ma_h265::PocState,
}

/// Segments de slice de l'image en cours.
struct Segments {
    sequence: u32,
    idx: u32,
    count: u64,
}

/// Unité de tête (§7.4.2.4.4) : ouvre une access unit après une slice, et ne suit jamais la
/// dernière.
fn hevc_opens(t: u8) -> bool {
    matches!(t, 32..=35 | 39 | 41..=44 | 48..=55)
}

/// Unité de queue : jamais avant la 1re slice.
fn hevc_trails(t: u8) -> bool {
    matches!(t, 38 | 40 | 45..=47 | 56..=63)
}

impl Hevc {
    fn name(t: u8) -> String {
        nal_name(ma_h265::nal_unit_name(t), t)
    }

    pub fn parameter(&mut self, nal: &[u8]) {
        let whole = unwrap_nal(nal, MAX_PARAM_SET_BYTES, &mut self.rbsp);
        self.cx.parse(&self.rbsp.data, whole, &mut Fast);
        self.active.stale = true;
    }

    pub fn open_sequence(&mut self, max_segments: Option<(u32, &'static str)>) {
        self.pictures = 0;
        self.max_segments = max_segments;
    }

    /// Fin de l'image : elle a tous ses segments.
    pub fn close_picture(&mut self, sink: &mut Sink<'_>) {
        if let (Some(s), Some((max, level))) = (self.segments.take(), self.max_segments)
            && s.count > u64::from(max)
        {
            let at = (s.sequence, s.idx);
            sink.raise(at, &rule::LEVEL_SLICES, "", true, || Detail {
                fact: Some(ma_core::facts::FactId::Level),
                ..Detail::new(vec![
                    uint(s.count),
                    uint(max),
                    text(level),
                    text("H.265 §A.4.2, table A.8"),
                ])
            });
        }
    }

    /// L'entrée lue a été coupée : ce qui suit ses unités de tête n'est pas connu.
    pub fn entry_cut(&mut self) {
        self.tail = None;
    }

    fn close_tail(&mut self, sink: &mut Sink<'_>) {
        let Some(t) = self.tail.take() else {
            return;
        };
        let at = (t.sequence, t.idx);
        sink.raise(at, &rule::ORDER_PREFIX_LATE, "", true, || {
            misplaced(Self::name(t.first), t.rank, HEVC_ORDER)
        });
    }

    pub fn entry<'a>(
        &mut self,
        units: impl Iterator<Item = &'a [u8]>,
        sink: &mut Sink<'_>,
    ) -> Entry {
        if sink.quiet {
            self.tail = None;
            self.sets.lose();
            // Les segments d'une entrée abîmée peuvent être ceux d'une autre image.
            self.close_picture(sink);
        }
        self.close_tail(sink);
        self.au = HevcAu::default();
        self.next = None;
        for u in units {
            self.unit(u, sink);
        }
        if let Some(n) = self.next.take()
            && let Some(first) = n.first.filter(|_| !sink.quiet)
        {
            self.tail = Some(Tail {
                sequence: sink.log.sequence(),
                idx: sink.idx,
                first,
                rank: self.au.units + 1,
            });
        }
        std::mem::take(&mut self.read)
    }

    fn unit(&mut self, nal: &[u8], sink: &mut Sink<'_>) {
        let &[b0, b1, ..] = nal else {
            return;
        };
        let t = (b0 >> 1) & 0x3F;
        if (b0 & 1, b1 >> 3) != (0, 0) {
            // Slice d'une autre couche : l'access unit continue, et les unités de tête lues depuis
            // la slice de base ne suivent pas sa dernière unité VCL.
            if t < 32
                && let Some(n) = self.next.take()
            {
                self.au.units += n.units;
            }
            return;
        }
        if t < 32 {
            if ma_es::is_slice(ma_core::Codec::Hevc, t) {
                self.slice(t, nal, sink);
            }
            return;
        }
        if hevc_opens(t) && self.au.vcl {
            self.next.get_or_insert_default();
        }
        let before = if self.next.is_some() {
            self.au.units
        } else {
            0
        };
        let au = self.next.as_mut().unwrap_or(&mut self.au);
        au.units += 1;
        let rank = au.units;
        match au.end {
            Some("sequence") if t == 37 => {}
            Some(end) => after_end(sink, end, || Self::name(t), before + rank, HEVC_ORDER),
            None => {}
        }
        match t {
            35 => {
                if au.aud.is_some() {
                    bad_aud(sink, "repeat", Self::name(35), rank, HEVC_ORDER);
                } else if let Some(first) = au.first {
                    bad_aud(sink, "late", Self::name(first), rank, HEVC_ORDER);
                }
                au.aud.get_or_insert(rank);
            }
            36 if au.vcl => au.end = au.end.or(Some("sequence")),
            37 if au.vcl => au.end = Some("stream"),
            // En tête d'une entrée, au tout début du flux, elle suit une image coupée.
            _ if hevc_trails(t) && !au.vcl && (au.first.is_some() || self.seen) => {
                au.early.get_or_insert((t, rank));
            }
            _ => {}
        }
        if hevc_opens(t) {
            au.first.get_or_insert(t);
        }
        if let 32..=34 = t {
            au.sets[usize::from(t - 32)] = true;
        }
        if t == 39 && self.transfers {
            unwrap_nal(nal, MAX_PARAM_SET_BYTES, &mut self.rbsp);
            let found = sei_messages(&self.rbsp.data, 2).find(|m| m.0 == 147);
            au.alternative = au.alternative.or(found.and_then(|m| m.1.first().copied()));
        }
        match t {
            32..=34 => {
                if t != 32 {
                    self.read.sets[usize::from(t - 33)] = true;
                }
                self.parameter(nal);
            }
            36 | 37 => {
                self.running = false;
                self.read.ended |= !self.read.pictures.is_empty();
            }
            62 => {
                self.read.rpu = true;
                self.read.dolby |= nal.get(2) == Some(&RPU_PREFIX);
            }
            _ => {}
        }
    }

    /// Image dont `h` est l'en-tête du 1er segment, et `poc` le POC.
    fn picture(&mut self, t: u8, temporal_id: u8, h: &ma_h265::SliceHeader, poc: Option<i32>) {
        let first = !std::mem::replace(&mut self.running, true);
        let bla = matches!(t, 16..=18);
        if ma_h265::is_irap(t) {
            self.skip_rasl = first || bla;
        }
        if h.stage < ma_h265::Stage::Picture {
            self.read.broken = true;
            return;
        }
        let rasl = matches!(t, 8 | 9);
        self.read.pictures.push(Picture {
            poc,
            opens: matches!(t, 19 | 20) || bla || (first && ma_h265::is_irap(t)),
            // `prevTid0Pic` (§8.3.1).
            anchor: temporal_id == 0 && !matches!(t, 6..=9) && !(t <= 14 && t.is_multiple_of(2)),
            skipped: rasl && self.skip_rasl,
            output: h.pic_output,
            ..Picture::default()
        });
    }

    /// 1re slice d'une image, de type `t`.
    fn begin(&mut self, t: u8) {
        self.read.units += 1;
        self.read.no_aud |= self.au.aud.is_none();
        if self.read.units == 1 {
            let [vps, sps, pps] = self.au.sets;
            self.read.start = Some(Start {
                nal: t,
                intra: true,
                vps,
                sps,
                pps,
                alternative: self.au.alternative,
            });
        }
    }

    fn slice(&mut self, t: u8, nal: &[u8], sink: &mut Sink<'_>) {
        let starts = nal.get(2).is_some_and(|b| b & 0x80 != 0);
        if starts {
            if let Some(n) = self.next.take() {
                self.au = n;
            } else if self.au.vcl {
                self.au = HevcAu::default();
            }
            if let Some((early, rank)) = self.au.early {
                sink.picture(&rule::ORDER_SUFFIX_EARLY, "", || {
                    misplaced(Self::name(early), rank, HEVC_ORDER)
                });
            }
        } else {
            // Suite de la même image : les unités de tête intercalées sont permises, sauf l'AUD.
            let (aud, before) = match self.next.take() {
                Some(n) => {
                    let before = self.au.units;
                    self.au.units += n.units;
                    (n.aud, before)
                }
                None if self.au.vcl => (None, 0),
                None => (self.au.aud.filter(|_| self.seen), 0),
            };
            if let Some(rank) = aud {
                bad_aud(sink, "inside", Self::name(t), before + rank, HEVC_ORDER);
            }
        }
        if starts {
            self.begin(t);
        }
        self.au.units += 1;
        let rank = self.au.units;
        if let Some(end) = self.au.end {
            after_end(sink, end, || Self::name(t), rank, HEVC_ORDER);
        }
        self.au.vcl = true;
        self.au.first.get_or_insert(t);
        self.seen = true;
        if starts {
            self.picture_type = t;
        } else if self.read.pictures.is_empty() && t != self.picture_type {
            // Le début de cette image manque.
            self.read.broken = true;
        }
        if starts {
            self.pictures += 1;
            self.close_picture(sink);
            self.segments = (!sink.quiet).then(|| Segments {
                sequence: sink.log.sequence(),
                idx: sink.idx,
                count: 0,
            });
        }
        if let Some(s) = &mut self.segments {
            s.count += 1;
        }

        unwrap_nal(nal, MAX_SLICE_BYTES, &mut self.rbsp);
        let ma_h265::Unit::Slice(h) = self.cx.parse(&self.rbsp.data, false, &mut Fast).unit else {
            self.read.broken = true;
            return;
        };
        // Un segment dépendant n'a pas de type : celui de la slice qu'il prolonge.
        if let Some(s) = self.read.start.as_mut().filter(|_| self.read.units == 1) {
            s.intra &= h.slice_type.is_none_or(|t| t == 2);
        }
        let clause = "H.265 §7.4.2.4.2";
        // Image RASL : celle d'une CRA de tête n'est pas décodée (§8.1.3), donc ne réclame rien.
        let decoded = !matches!(t, 8 | 9);
        let pps = u8::try_from(h.pps_id).ok().and_then(|i| self.cx.pps(i));
        let Some(pps) = pps else {
            self.active.set = None;
            self.read.broken = true;
            if decoded {
                let what = ("PPS", h.pps_id);
                self.sets
                    .missing(sink, what, || Self::name(t), rank, clause);
            }
            return;
        };
        let Some(sps) = self.cx.sps(pps.sps_id) else {
            self.active.set = None;
            self.read.broken = true;
            // Au-delà de 15, l'identifiant ne désigne aucun SPS : faute de syntaxe du PPS.
            if decoded && usize::from(pps.sps_id) < ma_h265::MAX_SPS {
                let what = ("SPS", u32::from(pps.sps_id));
                self.sets
                    .missing(sink, what, || Self::name(t), rank, clause);
            }
            return;
        };
        let irap = ma_h265::is_irap(t);
        self.sets.found(irap);
        let make = || profile::Hevc::new(sps, pps);
        let (set, changed) = self.active.of(h.pps_id, starts, make);
        if starts || changed {
            set.judge(sink);
        }
        if starts {
            set.judge_picture(irap, self.pictures, sink);
            let temporal_id = (nal[1] & 7).saturating_sub(1);
            let poc = hevc_poc(&mut self.poc, (sps, pps), t, temporal_id, &h);
            self.picture(t, temporal_id, &h, poc);
        }
    }
}

/// POC de l'image dont `h` est l'en-tête du 1er segment ; `None` s'il n'est pas lu jusque-là, ou si
/// ses jeux sont illisibles.
fn hevc_poc(
    state: &mut ma_h265::PocState,
    (sps, pps): (&ma_h265::Sps, &ma_h265::Pps),
    t: u8,
    temporal_id: u8,
    h: &ma_h265::SliceHeader,
) -> Option<i32> {
    let sized = sps.pic_size_in_ctbs().is_some_and(|(w, h)| w > 0 && h > 0);
    let usable = sized && sps.core_ok && pps.core_ok && h.stage >= ma_h265::Stage::Picture;
    usable.then(|| state.next(sps, t, temporal_id, h))
}

// --- MPEG-2 ------------------------------------------------------------------------------------

/// Extension que l'unité suivante doit être (H.262 §6.2.2).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Sequence,
    Picture,
}

/// Première trame d'une image codée en deux trames.
#[derive(Clone, Copy)]
struct FirstField {
    temporal_reference: u16,
    structure: u8,
    /// Un en-tête de séquence l'a suivie.
    header_after: bool,
}

#[allow(clippy::struct_excessive_bools)] // états indépendants de la lecture
#[derive(Default)]
pub(crate) struct Mpeg2 {
    cx: ma_mpeg2v::Context,
    units: u64,
    vcl: bool,
    gop: bool,
    /// Le flux porte des `sequence_extension` ; `Some(false)` : MPEG-1, jamais jugé.
    extended: Option<bool>,
    expect: Option<Expect>,
    /// `sequence_end_code` lu, sans en-tête depuis.
    ended: bool,
    /// En-tête de séquence lu, sans image depuis.
    header: bool,
    /// Une entrée a déjà été lue.
    started: bool,
    /// Cadrage des trames connu : la prochaine est la première de sa paire.
    framed: bool,
    /// `temporal_reference` et `picture_coding_type` de l'image en cours.
    picture: (u16, u8),
    field: Option<FirstField>,
    pub display: output::Display,
    /// `repeat_first_field` = 1 dans l'entrée.
    pub repeats: bool,
    /// L'entrée porte un en-tête de séquence, puis une image I.
    pub access: bool,
}

impl Mpeg2 {
    fn name(code: u8, unit: ma_mpeg2v::Unit) -> String {
        use ma_mpeg2v::Unit as U;
        match (code, unit) {
            (_, U::SequenceExtension) => "sequence_extension",
            (_, U::SequenceDisplayExtension) => "sequence_display_extension",
            (_, U::QuantMatrixExtension) => "quant_matrix_extension",
            (_, U::PictureCodingExtension { .. }) => "picture_coding_extension",
            (0x00, _) => "picture_header",
            (0x01..=0xAF, _) => "slice",
            (0xB2, _) => "user_data",
            (0xB3, _) => "sequence_header",
            (0xB5, _) => "extension_data",
            (0xB7, _) => "sequence_end_code",
            (0xB8, _) => "group_of_pictures_header",
            _ => return format!("start_code 0x{code:02X}"),
        }
        .to_owned()
    }

    pub fn parameter(&mut self, unit: &[u8], whole: bool) {
        self.cx.parse(unit, whole, &mut Fast);
    }

    pub fn entry<'a>(&mut self, units: impl Iterator<Item = &'a [u8]>, sink: &mut Sink<'_>) {
        self.open();
        self.expect = None;
        self.repeats = false;
        self.access = false;
        if sink.quiet {
            self.field = None;
            self.ended = false;
            self.header = false;
            self.framed = false;
            self.display.forget();
        }
        for u in units {
            self.unit(u, sink);
        }
        if sink.quiet {
            // L'en-tête de l'image qui les suivait a pu être perdu : ils ne disent rien de la prochaine.
            self.header = false;
            self.ended = false;
        }
        self.started = true;
    }

    /// Un en-tête de séquence ou de GOP précède une image entière ou une 1re trame, sauf dans une
    /// entrée abîmée et au début de la capture, où cette trame a pu manquer.
    fn frame_from_header(&mut self, sink: &Sink<'_>) {
        self.framed |= self.started && !sink.quiet;
    }

    fn open(&mut self) {
        self.units = 0;
        self.vcl = false;
        self.gop = false;
    }

    fn unit(&mut self, unit: &[u8], sink: &mut Sink<'_>) {
        use ma_mpeg2v::Unit as U;
        let Some(&code) = unit.first() else {
            return;
        };
        if matches!(code, 0x00 | 0xB3 | 0xB8) && self.vcl {
            self.open();
        }
        self.units += 1;
        let slice = (0x01..=0xAF).contains(&code);
        let kind = if slice {
            U::Other
        } else {
            let head = &unit[..unit.len().min(ma_es::MAX_HEADER_BYTES)];
            self.cx
                .parse(head, head.len() == unit.len(), &mut Fast)
                .unit
        };
        self.extension(code, kind, sink);
        self.vcl |= slice;
        match (code, kind) {
            (0xB3, _) => {
                if self.gop && self.extended == Some(true) {
                    bad_sequence(sink, "gop_first", "H.262 §6.1.1");
                }
                if std::mem::take(&mut self.ended) {
                    self.extended = None;
                }
                if let Some(f) = &mut self.field {
                    f.header_after = true;
                }
                self.frame_from_header(sink);
                self.header = true;
                self.expect = Some(Expect::Sequence);
            }
            (0xB8, _) => {
                self.gop = true;
                self.display.gop();
                self.field = None;
                self.frame_from_header(sink);
            }
            (0x00, k) => {
                if std::mem::take(&mut self.ended) {
                    bad_sequence(sink, "after_end", "H.262 §6.2.2");
                }
                self.expect = Some(Expect::Picture);
                if let U::Picture {
                    temporal_reference,
                    picture_coding_type,
                    ..
                } = k
                {
                    self.picture = (temporal_reference, picture_coding_type);
                    let after_header = std::mem::take(&mut self.header);
                    self.access |= after_header && picture_coding_type == 1;
                    if after_header && picture_coding_type == 3 && self.extended == Some(true) {
                        bad_sequence(sink, "b_picture", "H.262 §6.1.1.6");
                    }
                }
            }
            (0xB7, _) => {
                self.ended = self.extended == Some(true);
                self.display.forget();
                self.field = None;
            }
            (
                _,
                U::PictureCodingExtension {
                    picture_structure,
                    repeat_first_field,
                    ..
                },
            ) => {
                self.repeats |= repeat_first_field;
                self.pair_fields(picture_structure, sink);
                if let Some(seq) = self.cx.sequence() {
                    let set = profile::Mpeg2::new(seq);
                    set.judge(sink);
                    // Après `extension_start_code_identifier` (4 bits) et `f_code` (16 bits).
                    let dc = unit.get(3).map_or(0, |b| b >> 2 & 3);
                    set.judge_picture(self.picture.1, dc, repeat_first_field, sink);
                    // MPEG-1 n'a pas cette extension ; `low_delay` : une image trop grosse fait sauter
                    // des valeurs.
                    if seq.low_delay == Some(false) {
                        self.display.picture(self.picture, picture_structure, sink);
                    } else {
                        self.display.low_delay();
                    }
                }
            }
            (_, U::OtherExtension { id }) => {
                if let Some(seq) = self.cx.sequence() {
                    profile::Mpeg2::new(seq).judge_extension(id, sink);
                }
            }
            _ => {}
        }
    }

    /// L'extension attendue suit-elle immédiatement son en-tête ?
    fn extension(&mut self, code: u8, kind: ma_mpeg2v::Unit, sink: &mut Sink<'_>) {
        use ma_mpeg2v::Unit as U;
        let missing = match self.expect.take() {
            Some(Expect::Sequence) => {
                if kind == U::SequenceExtension {
                    self.extended = Some(true);
                    return;
                }
                if self.extended != Some(true) && !sink.quiet {
                    self.extended = Some(false);
                }
                "sequence_extension"
            }
            Some(Expect::Picture) if !matches!(kind, U::PictureCodingExtension { .. }) => {
                "picture_coding_extension"
            }
            _ => return,
        };
        if missing == "picture_coding_extension" {
            // Une image dont ni la trame ni l'ordre ne sont connus.
            self.display.forget();
        }
        if self.extended == Some(true) {
            let rank = self.units;
            sink.picture(&rule::ORDER_MPEG2_EXTENSION, missing, || {
                Detail::new(vec![
                    text(missing),
                    text(Self::name(code, kind)),
                    uint(rank),
                    text("H.262 §6.2.2"),
                ])
            });
        }
    }

    /// Les deux trames d'une image ont le même `temporal_reference` (§6.3.9) et des parités
    /// opposées : aucun en-tête de séquence ne les sépare (§6.1.1.6). Une trame n'est tenue pour
    /// la première que si le cadrage est connu ; sinon elle peut être la seconde d'une paire dont
    /// le début manque, et tout l'appariement serait décalé.
    fn pair_fields(&mut self, structure: u8, sink: &mut Sink<'_>) {
        let first = self.field.take();
        if !matches!(structure, 1 | 2) {
            self.framed = !sink.quiet;
            return;
        }
        match first {
            Some(f) if f.temporal_reference == self.picture.0 && f.structure != structure => {
                if f.header_after && self.extended == Some(true) {
                    bad_sequence(sink, "second_field", "H.262 §6.1.1.6");
                }
            }
            // Deux fois la même trame : une image manque, sans que l'on sache laquelle.
            Some(f) if f.temporal_reference == self.picture.0 => self.framed = false,
            _ if !self.framed => {}
            _ => {
                self.field = Some(FirstField {
                    temporal_reference: self.picture.0,
                    structure,
                    header_after: false,
                });
            }
        }
    }
}

fn bad_sequence(sink: &mut Sink<'_>, reason: &'static str, clause: &'static str) {
    sink.picture(&rule::ORDER_MPEG2_SEQUENCE, reason, || {
        Detail::new(vec![text(reason), text(clause)])
    });
}
