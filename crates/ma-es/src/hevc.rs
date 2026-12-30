//! HEVC (UIT-T H.265, Annex B), lu par `ma-h265`.
//!
//! - Nouvelle AU sur une tranche dont `first_slice_segment_in_pic_flag` vaut 1, ou sur un NAL
//!   32 à 35, 39, 41 à 44 ou 48 à 55 qui suit une tranche de l'AU courante (§7.4.2.4.4).
//! - 19 et 20 ⇒ `Idr` ; 21 ⇒ `Cra` ; 16 à 18 ⇒ `Bla` ; 8 et 9 ⇒ RASL ; 6 et 7 ⇒ RADL ; autre
//!   image précédée d'un SEI `recovery_point` (type 6, §D.3.8) ⇒ `PocRecovery`, et les images
//!   décodées après elle mais de POC inférieur sont ses images de tête.
//! - SEI préfixe (NAL 39) `user_data_registered_itu_t_t35` (type 4) « GA94 » de type 3 ⇒
//!   `captions`.
//! - `slice_type` du 1er segment de l'image (lu avec le `num_extra_slice_header_bits` du PPS,
//!   étape `Start`) ; PPS inconnu ou illisible ⇒ I pour une IRAP, sinon P.
//! - Un SPS ou un VPS de contenu différent du précédent de même identifiant, dans une image qui
//!   n'est pas IRAP, donne `syn-hevc-sps-redefined` ou `syn-hevc-vps-redefined` à la position du
//!   jeu, quand le 1er segment est lu, et seulement si ce jeu est celui qu'active l'image (le SPS
//!   du PPS du 1er segment, le VPS de ce SPS) : changer un jeu inactif est permis (§7.4.2.4.2).

use ma_bits::{Fast, Fault, Rbsp, rbsp_into};
use ma_core::{Codec, ParamKind, PictureType};
use ma_h265::{Context, Parsed, PocState, Stage, Unit, is_irap, rules};

use crate::display::{PicTiming, frame_fields};
use crate::events::{
    EsEvent, Events, FaultEvent, ParamSetEvent, Rearm, Received, Redefinitions, Sets, fnv1a,
};
use crate::framer::{NalKind, NalParser};
use crate::startcode::is_slice;
use crate::{
    AuEnds, AuMeta, INDEX_ONLY_SLICE_BYTES, MAX_HEADER_BYTES, MAX_PARAM_SET_BYTES,
    MAX_SLICE_HEADER_BYTES, NalLeading, ParamSet, Poc, RapClass, SyntaxLevel, kept_whole,
};

/// Fautes de dépendance (D4 c) et jeux qui les réarment.
const REARM: Rearm = &[
    (rules::SLICE_PPS_MISSING.def.id, &[ParamKind::Pps]),
    (rules::PPS_SPS_MISSING.def.id, &[ParamKind::Sps]),
    (rules::SPS_VPS_MISSING.def.id, &[ParamKind::Vps]),
    (
        ma_bits::rules::NOT_INTERPRETABLE.def.id,
        &[ParamKind::Sps, ParamKind::Pps],
    ),
];

fn nal_type(nal: &[u8]) -> u8 {
    (nal[0] >> 1) & 0x3F
}

/// Genre du jeu de paramètres de type `t`.
fn set_kind(t: u8) -> Option<ParamKind> {
    match t {
        32 => Some(ParamKind::Vps),
        33 => Some(ParamKind::Sps),
        34 => Some(ParamKind::Pps),
        _ => None,
    }
}

/// Unité du dernier `read`.
#[derive(Default)]
struct Last {
    ty: u8,
    es_offset: u64,
    len: u64,
    /// `first_slice_segment_in_pic_flag` d'une tranche.
    first: bool,
    /// Résultat de la lecture ; `None` : unité non lue (jeu identique, tranche sautée en
    /// `IndexOnly`).
    parsed: Option<Parsed>,
    hash: u64,
    bytes: Vec<u8>,
}

/// État de l'AU courante.
#[derive(Default)]
struct Au {
    meta: AuMeta,
    has_slice: bool,
    /// VPS et SPS redéfinis dans l'AU, jugés au 1er segment.
    redefined: Redefinitions,
    /// 1er message `recovery_point` lisible, en `PocRecovery`.
    recovery: Option<RapClass>,
    timing: Option<PicTiming>,
}

/// Suivi du POC et du dernier point de reprise.
#[derive(Default)]
struct Order {
    state: PocState,
    /// Rang de la séquence vidéo codée courante ; 0 avant la 1re image.
    cvs: u32,
    /// L'AU précédente finit la séquence ou le flux : la suivante en commence une.
    ended: bool,
    /// Dernier point d'accès, si c'est un point de reprise exact : son POC et `recovery_poc_cnt`.
    recovery: Option<(Poc, i32)>,
}

pub(crate) struct Hevc {
    ctx: Context,
    level: SyntaxLevel,
    rbsp: Rbsp,
    last: Last,
    sets: Sets,
    ev: Events,
    au: Au,
    order: Order,
}

impl Default for Hevc {
    fn default() -> Self {
        Self::new(SyntaxLevel::Full)
    }
}

impl Hevc {
    pub(crate) fn new(level: SyntaxLevel) -> Self {
        let mut ev = Events::new(level, REARM);
        ev.new_au(true);
        Self {
            ctx: Context::new(),
            level,
            rbsp: Rbsp::default(),
            last: Last::default(),
            sets: Sets::new(&[
                (ParamKind::Vps, ma_h265::MAX_VPS),
                (ParamKind::Sps, ma_h265::MAX_SPS),
                (ParamKind::Pps, ma_h265::MAX_PPS),
            ]),
            ev,
            au: Au::default(),
            order: Order::default(),
        }
    }

    fn parse(&mut self, unit: &[u8], whole: bool) {
        rbsp_into(unit, &mut self.rbsp);
        self.last.parsed = Some(self.ctx.parse(&self.rbsp.data, whole, &mut Fast));
    }

    /// Jeu de paramètres lu : événement s'il a changé, réarmement, redéfinition.
    fn param_set(&mut self, kind: ParamKind) {
        let (id, dep_on) = match self.last.parsed.as_ref().map(|p| &p.unit) {
            Some(Unit::Vps { id } | Unit::Sps { id }) => (*id, None),
            Some(Unit::Pps { id, sps_id }) => (*id, Some((ParamKind::Sps, *sps_id))),
            Some(_) => {
                // Identifiant illisible : un jeu retiré du contexte perd son empreinte.
                let ctx = &self.ctx;
                match kind {
                    ParamKind::Vps => self.sets.purge(kind, |i| ctx.vps(i).is_some()),
                    ParamKind::Sps => self.sets.purge(kind, |i| ctx.sps(i).is_some()),
                    _ => self.sets.purge(kind, |i| ctx.pps(i).is_some()),
                }
                return;
            }
            None => return,
        };
        let r = self.sets.record(Received {
            kind,
            id,
            hash: self.last.hash,
            len: self.last.len,
            dep_on,
        });
        self.ev.rearm(kind, id);
        let queued = self.ev.param_set(ParamSetEvent {
            es_offset: self.last.es_offset,
            serial: r.serial,
            kind,
            id,
            dep: r.dep,
            bytes: std::mem::take(&mut self.last.bytes).into_boxed_slice(),
        });
        if !queued {
            self.sets.forget(kind, id);
        }
        let rule = match kind {
            ParamKind::Vps => &rules::VPS_REDEFINED,
            ParamKind::Sps => &rules::SPS_REDEFINED,
            _ => return,
        };
        if r.redefined {
            let f = FaultEvent {
                es_offset: self.last.es_offset,
                stream_byte: 0,
                unit_type: self.last.ty,
                fault: Fault {
                    rule,
                    bit: 0,
                    value: i64::from(id),
                },
            };
            let at = self.ev.held_len();
            self.au.redefined.note(self.level, kind, id, at, f);
        }
    }

    /// En-tête de la tranche du dernier `read`, s'il a été lu.
    fn header(&self) -> Option<&ma_h265::SliceHeader> {
        match self.last.parsed.as_ref().map(|p| &p.unit) {
            Some(Unit::Slice(h)) => Some(h),
            _ => None,
        }
    }

    /// PPS, SPS et VPS qu'active la tranche du dernier `read` (ceux qui sont connus).
    fn active(&self) -> (Option<&ma_h265::Pps>, Option<&ma_h265::Sps>, Option<u8>) {
        let pps = self
            .header()
            .and_then(|h| u8::try_from(h.pps_id).ok())
            .and_then(|id| self.ctx.pps(id));
        let sps = pps.and_then(|p| self.ctx.sps(p.sps_id));
        (pps, sps, sps.map(|s| s.vps_id))
    }

    /// Durée affichée de l'image de la tranche du dernier `read`, et le `pic_struct` qui la dit.
    fn display_fields(&self) -> (u8, Option<u8>) {
        let Some(sps) = self.active().1 else {
            return (0, None);
        };
        if sps.vui.as_ref().is_some_and(|v| v.field_seq) {
            (1, None)
        } else if ma_h265::frame_field_info(sps) {
            let read = self.au.timing.and_then(|t| t.pic_struct(0));
            let read = read.filter(|&p| frame_fields(p) > 0);
            (read.map_or(0, frame_fields), read)
        } else if sps.complete {
            (2, None)
        } else {
            (0, None)
        }
    }

    /// Genre du jeu que cite `syn-not-interpretable` dans une tranche, dans l'ordre des
    /// vérifications de `ma-h265` : PPS (`start_ok`), SPS (`core_ok`, taille en CTB), PPS.
    fn subject(&self) -> Option<ParamKind> {
        let (pps, sps, _) = self.active();
        let pps = pps?;
        let sized = |s: &ma_h265::Sps| s.pic_size_in_ctbs().is_some_and(|(w, h)| w > 0 && h > 0);
        Some(match sps {
            Some(s) if pps.start_ok && !(s.core_ok && sized(s)) => ParamKind::Sps,
            _ => ParamKind::Pps,
        })
    }

    /// POC de l'image de la tranche du dernier `read` (sa 1re) ; tient le rang de la séquence vidéo
    /// codée : une nouvelle commence à une IDR, une BLA, à la 1re image et après une fin de
    /// séquence (IRAP à `NoRaslOutputFlag` = 1).
    fn poc(&mut self) -> Option<Poc> {
        let t = self.last.ty;
        let ended = std::mem::take(&mut self.order.ended);
        if ended || self.order.cvs == 0 || (16..=20).contains(&t) {
            self.order.cvs = self.order.cvs.wrapping_add(1);
        }
        if ended {
            self.order.state = PocState::default();
        }
        let tid = self.last.parsed.as_ref()?.temporal_id;
        let h = self
            .header()
            .filter(|h| h.stage >= Stage::Picture && !h.dependent)?;
        let (_, sps, _) = self.active();
        let mut state = self.order.state.clone();
        let value = state.next(sps?, t, tid, h);
        self.order.state = state;
        Some(Poc {
            cvs: self.order.cvs,
            value,
        })
    }

    /// Point d'accès et image de tête que donnent un SEI « recovery point » et le POC.
    fn recovery(&mut self, meta: &mut AuMeta, sei: Option<RapClass>) {
        if meta.rap != RapClass::None {
            self.order.recovery = None;
        } else if meta.leading.is_some() {
            // Images de tête d'une IRAP : le type de NAL décide.
        } else if let Some(rap) = sei {
            meta.rap = rap;
            // Un point approché n'est pas un départ : le point d'accès précédent reste en vigueur.
            if let RapClass::PocRecovery {
                poc_cnt,
                exact: true,
                ..
            } = rap
            {
                self.order.recovery = meta.poc.map(|p| (p, poc_cnt));
            }
        } else if let (Some(p), Some((at, poc_cnt))) = (meta.poc, self.order.recovery)
            && p.cvs == at.cvs
            && p.value < at.value
        {
            let correct = i64::from(p.value) >= i64::from(at.value) + i64::from(poc_cnt);
            meta.leading = Some(if correct {
                NalLeading::Decodable
            } else {
                NalLeading::Skippable
            });
        }
    }

    /// 1re tranche de l'AU : métadonnées, puis redéfinitions jugées.
    fn first_slice(&mut self) {
        let t = self.last.ty;
        self.au.has_slice = true;
        self.au.meta.poc = self.poc();
        (self.au.meta.display_fields, self.au.meta.pic_struct) = self.display_fields();
        let meta = &mut self.au.meta;
        meta.first_vcl_type = t;
        meta.reference = !(t <= 14 && t.is_multiple_of(2));
        meta.rap = match t {
            16..=18 => RapClass::Bla,
            19 | 20 => RapClass::Idr,
            21 => RapClass::Cra,
            _ => RapClass::None,
        };
        meta.leading = match t {
            6 | 7 => Some(NalLeading::Decodable),
            8 | 9 => Some(NalLeading::Skippable),
            _ => None,
        };
        let default = if is_irap(t) {
            PictureType::I
        } else {
            PictureType::P
        };
        let read = match self.last.parsed.as_ref().map(|p| &p.unit) {
            Some(Unit::Slice(h)) if h.first_slice_segment_in_pic => {
                h.slice_type.and_then(ma_h265::picture_type)
            }
            _ => None,
        };
        meta.picture = read.unwrap_or(default);
        // Le VPS et le SPS actifs ne changent qu'à une IRAP (§7.4.2.4.2) ; les autres peuvent
        // changer.
        let (_, sps, vps) = self.active();
        let sps = sps.map(|s| s.id).filter(|_| !is_irap(t));
        let vps = vps.filter(|_| !is_irap(t));
        let mut redefined = std::mem::take(&mut self.au.redefined);
        redefined.resolve(&mut self.ev, |kind, id| match kind {
            ParamKind::Vps => Some(id) == vps,
            _ => Some(id) == sps,
        });
    }

    fn faults(&mut self) {
        if self.ev.level() == SyntaxLevel::IndexOnly {
            return;
        }
        let (t, at) = (self.last.ty, self.last.es_offset);
        // Un jeu identique au précédent (non relu, D4 a) n'est pas signalé de nouveau.
        if set_kind(t).is_some()
            && self.last.parsed.is_some()
            && self.last.len >= MAX_PARAM_SET_BYTES as u64
        {
            let f = FaultEvent {
                es_offset: at,
                stream_byte: 0,
                unit_type: t,
                fault: Fault {
                    rule: &ma_bits::rules::UNIT_TOO_LONG,
                    bit: 0,
                    value: i64::try_from(self.last.len).unwrap_or(i64::MAX),
                },
            };
            self.ev.fault(f, t);
        }
        if let Some(p) = &self.last.parsed {
            let subject = if is_slice(Codec::Hevc, t) {
                self.subject()
            } else {
                None
            };
            self.ev
                .unit_faults(&p.faults, Some(&self.rbsp), at, t, t, subject);
        }
    }
}

impl NalParser for Hevc {
    fn header_cap(&self, first: u8) -> usize {
        match (first >> 1) & 0x3F {
            32..=34 => MAX_PARAM_SET_BYTES,
            t if is_slice(Codec::Hevc, t) && self.level == SyntaxLevel::IndexOnly => {
                INDEX_ONLY_SLICE_BYTES
            }
            t if is_slice(Codec::Hevc, t) => MAX_SLICE_HEADER_BYTES,
            _ => MAX_HEADER_BYTES,
        }
    }

    fn read(&mut self, unit: &[u8], len: u64, es_offset: u64) -> NalKind {
        let t = nal_type(unit);
        let whole = unit.len() as u64 == len;
        self.last.ty = t;
        self.last.es_offset = es_offset;
        self.last.len = len;
        self.last.parsed = None;
        self.last.first = false;
        match t {
            // Types VCL réservés (10 à 15, 22 à 31) : ignorés par le décodeur (§7.4.2.2), donc
            // ni tranche ni ouverture d'image ; listés comme les autres unités (bras final).
            _ if is_slice(Codec::Hevc, t) => {
                let first = unit.get(2).is_some_and(|b| b & 0x80 != 0);
                self.last.first = first;
                if self.level == SyntaxLevel::Full || first || !self.au.has_slice {
                    self.parse(unit, whole);
                }
                if first {
                    NalKind::FirstSlice
                } else {
                    NalKind::Slice
                }
            }
            32..=34 => {
                let kind = set_kind(t).unwrap_or(ParamKind::Vps);
                // Lu coupé s'il atteint la borne, comme le sera sa copie stockée.
                let whole = kept_whole(unit.len(), len, MAX_PARAM_SET_BYTES);
                self.last.hash = fnv1a(unit);
                if !self
                    .sets
                    .identical(kind, self.last.hash, len, ParamKind::Sps)
                {
                    self.last.bytes.clear();
                    self.last.bytes.extend_from_slice(unit);
                    self.parse(unit, whole);
                }
                NalKind::Opener
            }
            35 | 39 => {
                self.parse(unit, whole);
                if t == 35 {
                    NalKind::Delimiter
                } else {
                    NalKind::Opener
                }
            }
            41..=44 | 48..=55 => NalKind::Opener,
            _ => {
                if self.level == SyntaxLevel::Full {
                    self.parse(unit, whole);
                }
                NalKind::Other
            }
        }
    }

    fn add(&mut self) {
        let t = self.last.ty;
        let params = &mut self.au.meta.params;
        match t {
            32 => params.insert(ParamSet::VPS),
            33 => params.insert(ParamSet::SPS),
            34 => params.insert(ParamSet::PPS),
            35 => params.insert(ParamSet::AUD),
            39 => {
                params.insert(ParamSet::SEI);
                if let Some(Unit::Sei(info)) = self.last.parsed.as_ref().map(|p| &p.unit) {
                    self.au.meta.captions |= info.captions;
                    if self.au.timing.is_none() {
                        self.au.timing = PicTiming::find(self.rbsp.data.get(2..).unwrap_or(&[]));
                    }
                    if self.au.recovery.is_none() {
                        self.au.recovery =
                            info.recovery_poc_cnt.map(|poc_cnt| RapClass::PocRecovery {
                                poc_cnt,
                                broken_link: info.recovery_broken_link,
                                exact: info.recovery_exact_match,
                            });
                    }
                }
            }
            40 => params.insert(ParamSet::SEI),
            36 => self.au.meta.ends.end_of_seq = true,
            37 => self.au.meta.ends.end_of_stream = true,
            _ => {}
        }
        if let Some(kind) = set_kind(t) {
            self.param_set(kind);
        }
        self.faults();
        if is_slice(Codec::Hevc, t) && !self.au.has_slice {
            self.first_slice();
            self.ev.release();
        }
    }

    fn take(&mut self) -> AuMeta {
        let au = std::mem::take(&mut self.au);
        self.ev.new_au(true);
        let mut meta = au.meta;
        if au.has_slice {
            self.recovery(&mut meta, au.recovery);
        }
        self.order.ended |= meta.ends != AuEnds::default();
        meta
    }

    fn end(&mut self) {
        self.au.redefined.clear();
        self.ev.release();
    }

    fn events(&mut self, out: &mut Vec<EsEvent>) {
        self.ev.drain(out);
    }

    fn dropped(&self) -> u64 {
        self.ev.dropped()
    }

    fn access_from(&mut self, at: u64) {
        self.ev.access_from(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_kinds_and_caps() {
        let mut p = Hevc::default();
        assert_eq!(p.read(&[0x02, 0x01, 0x40], 3, 4), NalKind::Slice);
        assert_eq!(p.read(&[0x02], 1, 4), NalKind::Slice);
        assert_eq!(p.read(&[0x26, 0x01, 0x80], 3, 4), NalKind::FirstSlice);
        assert_eq!(p.read(&[40 << 1, 1], 2, 4), NalKind::Other);
        assert_eq!(p.read(&[41 << 1, 1], 2, 4), NalKind::Opener);
        assert_eq!(p.header_cap(0x26), MAX_SLICE_HEADER_BYTES);
        assert_eq!(p.header_cap(0x40), MAX_PARAM_SET_BYTES);
        assert_eq!(p.header_cap(39 << 1), MAX_HEADER_BYTES);
        assert_eq!(
            Hevc::new(SyntaxLevel::IndexOnly).header_cap(0x26),
            INDEX_ONLY_SLICE_BYTES
        );
    }

    #[test]
    fn unknown_slice_type_keeps_default() {
        let mut p = Hevc::default();
        // PPS 0 sans bits supplémentaires, puis tranche TRAIL_R de slice_type 3 (invalide).
        p.read(&[34 << 1, 1, 0b1100_0000], 3, 4);
        p.add();
        // first = 1, pps = 0 (1), slice_type = 3 (00100)
        p.read(&[1 << 1, 1, 0b1100_1000], 3, 10);
        p.add();
        assert_eq!(p.take().picture, PictureType::P);
    }
}
