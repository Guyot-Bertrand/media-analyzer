//! HEVC (UIT-T H.265, Annex B), lu par `ma-h265`.
//!
//! - Nouvelle AU sur une tranche dont `first_slice_segment_in_pic_flag` vaut 1, ou sur un NAL
//!   32 à 35, 39, 41 à 44 ou 48 à 55 qui suit une tranche de l'AU courante (§7.4.2.4.4).
//! - 19 et 20 ⇒ `Idr` ; 21 ⇒ `Cra` ; 16 à 18 ⇒ `Bla` ; 8 et 9 ⇒ RASL ; 6 et 7 ⇒ RADL.
//! - SEI préfixe (NAL 39) `user_data_registered_itu_t_t35` (type 4) « GA94 » de type 3 ⇒
//!   `captions`.
//! - `slice_type` du 1er segment de l'image (lu avec le `num_extra_slice_header_bits` du PPS,
//!   étape `Start`) ; PPS inconnu ou illisible ⇒ I pour une IRAP, sinon P.
//! - Un SPS ou un VPS de contenu différent du précédent de même identifiant, dans une image qui
//!   n'est pas IRAP, donne `syn-hevc-sps-redefined` ou `syn-hevc-vps-redefined` à la position du
//!   jeu, quand le 1er segment est lu.

use ma_bits::{Fast, Fault, Rbsp, rbsp_into};
use ma_core::{ParamKind, PictureType};
use ma_h265::{Context, Parsed, Unit, is_irap, rules};

use crate::events::{EsEvent, Events, FaultEvent, ParamSetEvent, Rearm, Received, Sets, fnv1a};
use crate::framer::{NalKind, NalParser};
use crate::{
    AuMeta, INDEX_ONLY_SLICE_BYTES, MAX_HEADER_BYTES, MAX_PARAM_SET_BYTES, MAX_SLICE_HEADER_BYTES,
    NalLeading, ParamSet, RapClass, SyntaxLevel,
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
    /// Jeux redéfinis dans l'AU : position parmi les événements retenus, faute.
    redefined: Vec<(usize, FaultEvent)>,
}

pub(crate) struct Hevc {
    ctx: Context,
    level: SyntaxLevel,
    rbsp: Rbsp,
    last: Last,
    sets: Sets,
    ev: Events,
    au: Au,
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
        self.ev.param_set(ParamSetEvent {
            es_offset: self.last.es_offset,
            serial: r.serial,
            kind,
            id,
            dep: r.dep,
            bytes: std::mem::take(&mut self.last.bytes).into_boxed_slice(),
        });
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
            self.au.redefined.push((self.ev.held_len(), f));
        }
    }

    /// 1re tranche de l'AU : métadonnées, puis redéfinitions jugées.
    fn first_slice(&mut self) {
        let t = self.last.ty;
        self.au.has_slice = true;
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
        // Le VPS et le SPS en vigueur ne changent qu'à une IRAP (§7.4.2.4.2).
        for (at, f) in std::mem::take(&mut self.au.redefined).into_iter().rev() {
            if !is_irap(t) {
                self.ev.insert_held(at, f, f.unit_type);
            }
        }
    }

    fn faults(&mut self) {
        if self.ev.level() == SyntaxLevel::IndexOnly {
            return;
        }
        let (t, at) = (self.last.ty, self.last.es_offset);
        if set_kind(t).is_some() && self.last.len > MAX_PARAM_SET_BYTES as u64 {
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
            self.ev.unit_faults(&p.faults, Some(&self.rbsp), at, t, t);
        }
    }
}

impl NalParser for Hevc {
    fn header_cap(&self, first: u8) -> usize {
        match (first >> 1) & 0x3F {
            32..=34 => MAX_PARAM_SET_BYTES,
            0..=31 if self.level == SyntaxLevel::IndexOnly => INDEX_ONLY_SLICE_BYTES,
            0..=31 => MAX_SLICE_HEADER_BYTES,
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
            0..=31 => {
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
                NalKind::Opener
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
                }
            }
            40 => params.insert(ParamSet::SEI),
            _ => {}
        }
        if let Some(kind) = set_kind(t) {
            self.param_set(kind);
        }
        self.faults();
        if t <= 31 && !self.au.has_slice {
            self.first_slice();
            self.ev.release();
        }
    }

    fn take(&mut self) -> AuMeta {
        let au = std::mem::take(&mut self.au);
        self.ev.new_au(true);
        au.meta
    }

    fn end(&mut self) {
        self.au.redefined.clear();
        self.ev.release();
    }

    fn events(&mut self, out: &mut Vec<EsEvent>) {
        self.ev.drain(out);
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
