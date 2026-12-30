//! H.264 (ISO/CEI 14496-10, Annex B), lu par `ma-h264`.
//!
//! - Nouvelle AU sur un NAL 9, 7, 8, 6 ou 14 à 18 qui suit une tranche de l'AU courante, ou sur
//!   une tranche (1, 5) dont `first_mb_in_slice` vaut 0 (§7.4.1.2.3). Avec des plans de couleur
//!   séparés (4:4:4, `separate_colour_plane_flag = 1`), seule la tranche du plan 0
//!   (`colour_plane_id = 0`) ouvre une AU (§7.4.1.2.4).
//! - Le NAL 14 (préfixe SVC/MVC) n'ouvre une AU « après une tranche » que s'il suit la dernière
//!   tranche de l'image (§7.4.1.2.3) : un NAL 14 précède aussi chaque tranche d'une AU SVC/MVC.
//!   Ces flux sont hors des profils visés ; ils seraient coupés à tort entre deux tranches.
//! - Type d'image : `slice_type` de la 1re tranche de l'AU (étape `Start`, qui n'exige aucun
//!   jeu) ; `frame_num` et la structure (champ) exigent l'étape `Picture` (SPS `core_ok`, PPS
//!   `picture_ok`). Sinon : P, `Field::Frame`, `frame_num: None`.
//! - SEI « recovery point » (type 6) ⇒ `Recovery` sur toute image codée non IDR (I, P ou B),
//!   avec le `broken_link_flag` du SEI.
//! - SEI `user_data_registered_itu_t_t35` (type 4) « GA94 » de type 3 ⇒ `captions`.
//! - Un SPS de contenu différent du précédent de même identifiant, dans une image qui n'est pas
//!   IDR, donne `syn-h264-sps-redefined` à la position du SPS, quand la 1re tranche est lue, et
//!   seulement si ce SPS est celui qu'active l'image (celui du PPS de sa 1re tranche) : changer
//!   un SPS inactif est permis (§7.4.1.2.1).
//! - Règle du découpeur (`first_mb_in_slice` = 0) et `slice_type` d'une tranche coupée avant
//!   `pic_parameter_set_id` (que `ma-h264` ne range pas en `Unit::Slice`) : lus par
//!   `ma_h264::slice_start`, le code de lecture de l'en-tête.

use ma_bits::{Fast, Fault, Rbsp, rbsp_into};
use ma_core::{Codec, ParamKind};
use ma_h264::{Context, Parsed, Stage, Unit, rules};

use crate::display::{PicTiming, frame_fields};
use crate::events::{
    EsEvent, Events, FaultEvent, ParamSetEvent, Rearm, Received, Redefinitions, Sets, fnv1a,
};
use crate::framer::{NalKind, NalParser};
use crate::startcode::is_slice;
use crate::{
    AuMeta, Field, INDEX_ONLY_SLICE_BYTES, MAX_HEADER_BYTES, MAX_PARAM_SET_BYTES,
    MAX_SLICE_HEADER_BYTES, ParamSet, RapClass, SyntaxLevel, kept_whole,
};

/// Fautes de dépendance (D4 c) et jeux qui les réarment. `syn-h264-slice-pps-missing` a pour
/// valeur l'identifiant du PPS : seule l'arrivée de ce PPS la réarme. Un SPS absent est signalé
/// à part (`syn-h264-pps-sps-missing`, valeur : identifiant du SPS), réarmé par ce SPS (F22 :
/// le cas « PPS présent, SPS absent » a sa propre règle depuis le contrôle à l'activation).
const REARM: Rearm = &[
    (rules::SLICE_PPS_MISSING.def.id, &[ParamKind::Pps]),
    (rules::PPS_SPS_MISSING.def.id, &[ParamKind::Sps]),
    (
        ma_bits::rules::NOT_INTERPRETABLE.def.id,
        &[ParamKind::Sps, ParamKind::Pps],
    ),
];

/// Unité du dernier `read`.
#[derive(Default)]
struct Last {
    ty: u8,
    ref_idc: u8,
    es_offset: u64,
    len: u64,
    /// Résultat de la lecture ; `None` : unité non lue (jeu identique, tranche sautée en
    /// `IndexOnly`).
    parsed: Option<Parsed>,
    /// Empreinte d'un jeu de paramètres lu, et ses octets.
    hash: u64,
    bytes: Vec<u8>,
}

/// État de l'AU courante.
#[derive(Default)]
struct Au {
    meta: AuMeta,
    has_slice: bool,
    recovery: Option<(u32, bool)>,
    /// SPS redéfinis dans l'AU, jugés à la 1re tranche.
    redefined: Redefinitions,
    timing: Option<PicTiming>,
}

pub(crate) struct H264 {
    ctx: Context,
    level: SyntaxLevel,
    rbsp: Rbsp,
    last: Last,
    sets: Sets,
    ev: Events,
    au: Au,
}

impl Default for H264 {
    fn default() -> Self {
        Self::new(SyntaxLevel::Full)
    }
}

impl H264 {
    pub(crate) fn new(level: SyntaxLevel) -> Self {
        let mut ev = Events::new(level, REARM);
        ev.new_au(true);
        Self {
            ctx: Context::new(),
            level,
            rbsp: Rbsp::default(),
            last: Last::default(),
            sets: Sets::new(&[
                (ParamKind::Sps, ma_h264::MAX_SPS),
                (ParamKind::Pps, ma_h264::MAX_PPS),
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
            Some(Unit::Sps { id }) => (*id, None),
            Some(Unit::Pps { id, sps_id }) => (*id, Some((ParamKind::Sps, *sps_id))),
            Some(_) => {
                // Identifiant illisible : un jeu retiré du contexte perd son empreinte.
                let ctx = &self.ctx;
                match kind {
                    ParamKind::Pps => self.sets.purge(kind, |i| ctx.pps(i).is_some()),
                    _ => self.sets.purge(kind, |i| ctx.sps(i).is_some()),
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
        if r.redefined && kind == ParamKind::Sps {
            let f = FaultEvent {
                es_offset: self.last.es_offset,
                stream_byte: 0,
                unit_type: self.last.ty,
                fault: Fault {
                    rule: &rules::SPS_REDEFINED,
                    bit: 0,
                    value: i64::from(id),
                },
            };
            let at = self.ev.held_len();
            self.au.redefined.note(self.level, kind, id, at, f);
        }
    }

    /// SPS qu'active une tranche : celui de son PPS.
    fn active_sps(&self, h: Option<&ma_h264::SliceHeader>) -> Option<u8> {
        let pps = u8::try_from(h?.pps_id).ok()?;
        Some(self.ctx.pps(pps)?.sps_id)
    }

    /// Durée affichée de l'image de la tranche `h`, de SPS `sps`.
    fn display_fields(&self, h: &ma_h264::SliceHeader, sps: Option<u8>) -> u8 {
        if h.field_pic {
            return 1;
        }
        let Some(sps) = sps.and_then(|id| self.ctx.sps(id)) else {
            return 0;
        };
        match sps.vui.as_ref().filter(|v| v.pic_struct_present) {
            Some(v) => {
                let delays = v.nal_hrd.as_ref().or(v.vcl_hrd.as_ref()).map_or(0, |h| {
                    u32::from(h.cpb_removal_delay_length) + u32::from(h.dpb_output_delay_length)
                });
                let read = self.au.timing.and_then(|t| t.pic_struct(delays));
                read.map_or(0, frame_fields)
            }
            None if sps.complete => 2,
            None => 0,
        }
    }

    /// Genre du jeu que cite `syn-not-interpretable` dans une tranche : le SPS du PPS, vérifié
    /// le premier par `ma-h264`, puis le PPS.
    fn subject(&self) -> Option<ParamKind> {
        let sps = self
            .active_sps(match self.last.parsed.as_ref().map(|p| &p.unit) {
                Some(Unit::Slice(h)) => Some(h),
                _ => None,
            })
            .and_then(|id| self.ctx.sps(id))?;
        Some(if sps.core_ok {
            ParamKind::Pps
        } else {
            ParamKind::Sps
        })
    }

    /// 1re tranche de l'AU : métadonnées, puis redéfinitions jugées et événements rendus.
    fn first_slice(&mut self) {
        let t = self.last.ty;
        self.au.has_slice = true;
        self.au.meta.first_vcl_type = t;
        self.au.meta.reference = self.last.ref_idc != 0;
        if t == 5 {
            self.au.meta.rap = RapClass::Idr;
        }
        let header = match self.last.parsed.as_ref().map(|p| &p.unit) {
            Some(Unit::Slice(h)) => Some(*h),
            _ => None,
        };
        let slice_type = match header {
            Some(h) => Some(h.slice_type),
            None if is_slice(Codec::H264, t) && self.last.parsed.is_some() => {
                // Tranche coupée avant `pic_parameter_set_id` ; l'index le lisait déjà.
                ma_h264::slice_start(&self.rbsp.data)
                    .slice_type
                    .and_then(|t| u8::try_from(t).ok())
            }
            None => None,
        };
        if let Some(p) = slice_type.and_then(ma_h264::picture_type) {
            self.au.meta.picture = p;
        }
        let active = self.active_sps(header.as_ref());
        if let Some(h) = header
            && h.stage >= Stage::Picture
        {
            self.au.meta.display_fields = self.display_fields(&h, active);
            self.au.meta.frame_num = Some(h.frame_num);
            self.au.meta.field = match (h.field_pic, h.bottom_field) {
                (false, _) => Field::Frame,
                (true, false) => Field::Top,
                (true, true) => Field::Bottom,
            };
        }
        // Le SPS actif ne change qu'à un IDR (§7.4.1.2.1) ; un autre SPS peut changer.
        let active = active.filter(|_| t != 5);
        let mut redefined = std::mem::take(&mut self.au.redefined);
        redefined.resolve(&mut self.ev, |_, id| Some(id) == active);
    }

    fn faults(&mut self) {
        if self.ev.level() == SyntaxLevel::IndexOnly {
            return;
        }
        let (t, at) = (self.last.ty, self.last.es_offset);
        // Un jeu identique au précédent (non relu, D4 a) n'est pas signalé de nouveau.
        if matches!(t, 7 | 8)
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
            let subject = if is_slice(Codec::H264, t) {
                self.subject()
            } else {
                None
            };
            self.ev
                .unit_faults(&p.faults, Some(&self.rbsp), at, t, t, subject);
        }
    }
}

impl NalParser for H264 {
    fn header_cap(&self, first: u8) -> usize {
        match first & 0x1F {
            7 | 8 => MAX_PARAM_SET_BYTES,
            1..=5 if self.level == SyntaxLevel::IndexOnly => INDEX_ONLY_SLICE_BYTES,
            1..=5 => MAX_SLICE_HEADER_BYTES,
            _ => MAX_HEADER_BYTES,
        }
    }

    fn read(&mut self, unit: &[u8], len: u64, es_offset: u64) -> NalKind {
        let ty = unit[0] & 0x1F;
        let whole = unit.len() as u64 == len;
        self.last.ty = ty;
        self.last.ref_idc = (unit[0] >> 5) & 3;
        self.last.es_offset = es_offset;
        self.last.len = len;
        self.last.parsed = None;
        match ty {
            7 | 8 => {
                // Lu coupé s'il atteint la borne, comme le sera sa copie stockée.
                let whole = kept_whole(unit.len(), len, MAX_PARAM_SET_BYTES);
                let kind = if ty == 7 {
                    ParamKind::Sps
                } else {
                    ParamKind::Pps
                };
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
            6 | 9 => {
                self.parse(unit, whole);
                if ty == 9 {
                    NalKind::Delimiter
                } else {
                    NalKind::Opener
                }
            }
            14..=18 => NalKind::Opener,
            1 | 5 => {
                rbsp_into(unit, &mut self.rbsp);
                let first = ma_h264::slice_start(&self.rbsp.data).first_mb == Some(0);
                if self.level == SyntaxLevel::Full || first || !self.au.has_slice {
                    self.last.parsed = Some(self.ctx.parse(&self.rbsp.data, whole, &mut Fast));
                }
                let plane = match self.last.parsed.as_ref().map(|p| &p.unit) {
                    Some(Unit::Slice(h)) => h.colour_plane_id,
                    _ => 0,
                };
                // Plans de couleur séparés : les tranches Cb et Cr (plans 1 et 2) ont aussi
                // `first_mb_in_slice = 0`, mais appartiennent à l'image du plan 0.
                if first && plane == 0 {
                    NalKind::FirstSlice
                } else {
                    NalKind::Slice
                }
            }
            2..=4 => {
                if self.level == SyntaxLevel::Full {
                    self.parse(unit, whole);
                }
                NalKind::Slice
            }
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
        match t {
            6 => {
                self.au.meta.params.insert(ParamSet::SEI);
                if let Some(Unit::Sei(info)) = self.last.parsed.as_ref().map(|p| &p.unit) {
                    if self.au.recovery.is_none() {
                        self.au.recovery = info
                            .recovery_frame_cnt
                            .map(|cnt| (cnt, info.recovery_broken_link));
                    }
                    self.au.meta.captions |= info.captions;
                    if self.au.timing.is_none() {
                        self.au.timing = PicTiming::find(self.rbsp.data.get(1..).unwrap_or(&[]));
                    }
                }
            }
            7 => {
                self.au.meta.params.insert(ParamSet::SPS);
                self.param_set(ParamKind::Sps);
            }
            8 => {
                self.au.meta.params.insert(ParamSet::PPS);
                self.param_set(ParamKind::Pps);
            }
            9 => self.au.meta.params.insert(ParamSet::AUD),
            10 => self.au.meta.ends.end_of_seq = true,
            11 => self.au.meta.ends.end_of_stream = true,
            _ => {}
        }
        self.faults();
        if matches!(t, 1..=5) && !self.au.has_slice {
            self.first_slice();
            self.ev.release();
        }
    }

    fn take(&mut self) -> AuMeta {
        let au = std::mem::take(&mut self.au);
        self.ev.new_au(true);
        let mut meta = au.meta;
        if let Some((frame_cnt, broken_link)) = au.recovery
            && meta.rap == RapClass::None
            && au.has_slice
        {
            meta.rap = RapClass::Recovery {
                frame_cnt,
                broken_link,
            };
        }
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
    fn pending_redefinitions_are_bounded() {
        // SPS 0 en profil Main puis Baseline, en alternance, sans tranche.
        let main = [0x67, 77, 0, 40, 0xED, 0x00, 0xA0, 0x0B, 0x72];
        let mut base = main;
        base[1] = 66;
        for level in [SyntaxLevel::Full, SyntaxLevel::IndexOnly] {
            let mut p = H264::new(level);
            for i in 0..200 {
                let sps = if i % 2 == 0 { &main } else { &base };
                p.read(sps, 9, 4 + 13 * i);
                p.add();
            }
            let pending = usize::from(level == SyntaxLevel::Full);
            assert_eq!(p.au.redefined.len(), pending);
        }
    }

    #[test]
    fn unit_kinds() {
        let mut p = H264::default();
        // first_mb = 0 (1) ; first_mb = 1 (010) ; ue illisible.
        assert_eq!(p.read(&[0x65, 0b1000_1000], 2, 4), NalKind::FirstSlice);
        assert_eq!(p.read(&[0x41, 0b0100_1000], 2, 4), NalKind::Slice);
        assert_eq!(p.read(&[0x41], 1, 4), NalKind::Slice);
        assert_eq!(p.read(&[0x02, 0x80], 2, 4), NalKind::Slice);
        assert_eq!(p.read(&[0x0C], 1, 4), NalKind::Other);
        assert_eq!(p.read(&[0x2E], 1, 4), NalKind::Opener);
        assert_eq!(p.take(), AuMeta::default());
        assert_eq!(p.header_cap(0x67), MAX_PARAM_SET_BYTES);
        assert_eq!(p.header_cap(0x41), MAX_SLICE_HEADER_BYTES);
        assert_eq!(
            H264::new(SyntaxLevel::IndexOnly).header_cap(0x65),
            INDEX_ONLY_SLICE_BYTES
        );
        assert_eq!(p.header_cap(0x06), MAX_HEADER_BYTES);
    }
}
