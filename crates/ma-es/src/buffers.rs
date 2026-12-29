//! Ce qu'une image dit aux modèles de buffer, image après image : ce que déclarent ses jeux de paramètres
//! ([`BufferDecl`]) et ses propres délais ([`BufferPicture`]).
//!
//! Mêmes valeurs que [`crate::au_timings`], mais un seul contexte de lecture sert à tout le flux : un
//! contexte neuf par image coûterait plus que la simulation.

use std::sync::Arc;

use ma_bits::Fast;
use ma_core::facts::VideoFacts;
use ma_core::{Codec, ParamKind, Rational};

use crate::decl::{TimingDecl, avc_timing, hevc_timing, mpeg2_timing};
use crate::startcode::{is_slice, unit_type};
use crate::syntax::{Ctx, StoredParam, SyntaxContext, context, param_kind, units};
use crate::timing::{AuTiming, read, second_picture};

/// Déclarations d'une séquence.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferDecl {
    /// Faits du seul SPS (HEVC : et de son VPS ; cadence d'après `pic_struct`) ou de la seule séquence MPEG-2.
    pub facts: VideoFacts,
    pub timing: TimingDecl,
    /// Tick d'horloge du HRD, en secondes ; `None` : non déclaré, ou MPEG-2.
    pub tick: Option<Rational>,
    /// Ses débits sont dans `facts.bit_rate` ; `None` : aucun HRD, ou un HRD illisible.
    pub hrd: Option<HrdDecl>,
    /// Un HRD est là sans pouvoir être lu en entier : son absence de `hrd` ne prouve rien.
    pub hrd_unreadable: bool,
    /// Cadence déclarée fixe, au sens du HRD ; `None` : libre, ou MPEG-2.
    pub fixed: Option<FixedRate>,
    /// Le SPS annonce `pic_struct` dans la SEI `pic_timing`.
    pub pic_struct: bool,
    /// MPEG-1 : ni profil, ni niveau.
    pub mpeg1: bool,
}

/// HRD d'une séquence, hormis ses débits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HrdDecl {
    /// Longueur en bits de `cpb_removal_delay` (HEVC : `au_cpb_removal_delay_minus1`).
    pub delay_bits: u8,
    /// HEVC : le HRD décrit aussi des unités de décodage.
    pub decoding_units: bool,
}

/// Cadence fixe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedRate {
    /// HEVC : `elemental_duration_in_tc_minus1` + 1 ; 1 en H.264.
    pub elemental: u16,
    /// Vaut aussi d'une séquence à la suivante.
    pub across: bool,
}

/// Image codée d'une entrée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferPicture {
    pub timing: AuTiming,
    pub pic_struct: Option<u8>,
    /// HEVC : `TemporalId` > 0, ou image RASL, RADL ou SLNR (`prevNonDiscardablePic`, H.265 §C.2.3).
    pub discardable: bool,
    /// HEVC : `BLA_W_RADL` ou `BLA_N_LP`.
    pub bla_without_rasl: bool,
}

/// Ce que dit une entrée de l'index.
#[derive(Debug, Clone)]
pub struct BufferEntry {
    pub decl: Arc<BufferDecl>,
    /// Une, ou deux pour une paire de champs.
    pub pictures: Vec<BufferPicture>,
}

/// VPS et SPS actifs.
type Ids = (Option<u8>, Option<u8>);

/// Lecture d'un flux, une entrée après l'autre.
#[derive(Clone)]
pub struct BufferWalker {
    cx: SyntaxContext,
    /// Dernière déclaration, et les jeux (VPS, SPS) qui la donnent.
    last: Option<(Ids, Arc<BufferDecl>)>,
    /// Un jeu de séquence est arrivé depuis.
    stale: bool,
    /// HEVC : dernier `pic_struct` lu, dont dépend la cadence.
    shown: Option<u8>,
}

impl BufferWalker {
    /// Lecture qui part des jeux `params`, en vigueur avant la première entrée.
    #[must_use]
    pub fn new(codec: Codec, params: &[StoredParam<'_>]) -> BufferWalker {
        BufferWalker {
            cx: context(codec, params),
            last: None,
            stale: false,
            shown: None,
        }
    }

    /// Dernier `pic_struct` lu, dont dépend la cadence HEVC : le seul état que les jeux ne redonnent pas.
    #[must_use]
    pub fn shown(&self) -> Option<u8> {
        self.shown
    }

    /// Lecture reprise après l'image de [`BufferWalker::shown`].
    pub fn resume_shown(&mut self, shown: Option<u8>) {
        self.shown = shown;
        self.stale = true;
    }

    /// Jeux reçus hors des entrées, ou dans des entrées sautées, par ordre de réception.
    pub fn params(&mut self, params: &[StoredParam<'_>]) {
        for p in params {
            self.cx.read_set(p);
        }
        self.stale |= !params.is_empty();
    }

    /// Comme [`BufferWalker::params`], pour des jeux en Annexe B.
    pub fn sets(&mut self, units_of: &[u8]) {
        let codec = self.cx.codec();
        for (_, u) in units(codec, units_of) {
            self.set(unit_type(codec, u[0]), u);
        }
    }

    /// Entrée suivante ; `None` si l'image n'est pas interprétable (jeux absents ou illisibles, aucune
    /// tranche). Ses jeux de paramètres sont gardés dans tous les cas.
    pub fn next(&mut self, entry: &[u8]) -> Option<BufferEntry> {
        let codec = self.cx.codec();
        let mut pps = None;
        let mut head = [0; 2];
        let mut sliced = false;
        for (_, u) in units(codec, entry) {
            let t = unit_type(codec, u[0]);
            if is_slice(codec, t) {
                sliced = true;
                if codec != Codec::Mpeg2 {
                    let start = &u[..u.len().min(crate::MAX_SLICE_HEADER_BYTES)];
                    let whole = start.len() == u.len();
                    pps = self.cx.parse(start, whole, &mut Fast).slice_pps();
                    head = [u[0], u.get(1).copied().unwrap_or(0)];
                }
                break;
            }
            self.set(t, u);
        }
        let active = self.cx.activated_by(pps);
        self.cx.set_sei_sps(active.sps.filter(|_| active.found));
        if !sliced || !self.cx.interpretable(&active) {
            for (_, u) in units(codec, entry) {
                self.set(unit_type(codec, u[0]), u);
            }
            return None;
        }
        let ids = (active.vps, active.sps);
        let mut decl = self.decl(ids)?;
        let second = if self.may_pair() {
            second_picture(&self.cx, entry)
        } else {
            None
        };
        let parts = match second.and_then(|at| entry.split_at_checked(at)) {
            Some((first, second)) => vec![first, second],
            None => vec![entry],
        };
        let (discardable, bla_without_rasl) = match codec {
            Codec::Hevc => temporal(head),
            _ => (false, false),
        };
        let pictures: Vec<_> = parts
            .into_iter()
            .map(|au| BufferPicture {
                timing: read(&mut self.cx, au),
                pic_struct: decl.pic_struct.then(|| self.pic_struct(au)).flatten(),
                discardable,
                bla_without_rasl,
            })
            .collect();
        let shown = pictures.first().and_then(|p| p.pic_struct);
        if codec == Codec::Hevc && shown.is_some() && shown != self.shown {
            self.shown = shown;
            self.stale = true;
            decl = self.decl(ids)?;
        }
        // Un jeu reçu après la première tranche vaut pour l'entrée suivante.
        self.stale |= units(codec, entry).any(|(_, u)| is_sequence(codec, unit_type(codec, u[0])));
        Some(BufferEntry { decl, pictures })
    }

    fn set(&mut self, t: u8, u: &[u8]) {
        let codec = self.cx.codec();
        if param_kind(codec, t).is_some() || (codec == Codec::Mpeg2 && t == 0xB5) {
            self.cx.parse(u, true, &mut Fast);
            self.stale |= is_sequence(codec, t);
        }
    }

    /// Une entrée peut porter une paire de champs.
    fn may_pair(&self) -> bool {
        match &self.cx.ctx {
            Ctx::H264(c) => {
                let interlaced = |id| c.sps(id).is_some_and(|s| !s.frame_mbs_only);
                (0..32).any(interlaced)
            }
            Ctx::Hevc(_) => false,
            Ctx::Mpeg2(c) => c
                .sequence()
                .is_some_and(|s| s.progressive_sequence == Some(false)),
        }
    }

    fn decl(&mut self, ids: Ids) -> Option<Arc<BufferDecl>> {
        if let Some((of, decl)) = &self.last
            && *of == ids
            && !self.stale
        {
            return Some(Arc::clone(decl));
        }
        let new = declared(&self.cx, ids.1, self.shown)?;
        self.stale = false;
        // Le même objet tant que rien ne change : l'appelant peut comparer les pointeurs.
        let decl = match self.last.take() {
            Some((_, old)) if *old == new => old,
            _ => Arc::new(new),
        };
        self.last = Some((ids, Arc::clone(&decl)));
        Some(decl)
    }

    fn pic_struct(&mut self, au: &[u8]) -> Option<u8> {
        let codec = self.cx.codec();
        let sei = if codec == Codec::H264 { 6 } else { 39 };
        let mut found = None;
        for (_, u) in units(codec, au).filter(|(_, u)| unit_type(codec, u[0]) == sei) {
            found = found.or(match self.cx.parse(u, true, &mut Fast) {
                crate::syntax::Parsed::H264(ma_h264::Parsed {
                    unit: ma_h264::Unit::Sei(i),
                    ..
                }) => i.pic_struct,
                crate::syntax::Parsed::Hevc(ma_h265::Parsed {
                    unit: ma_h265::Unit::Sei(i),
                    ..
                }) => i.pic_struct,
                _ => None,
            });
        }
        found
    }
}

/// Jeu qui peut changer [`BufferDecl`].
fn is_sequence(codec: Codec, t: u8) -> bool {
    (codec == Codec::Mpeg2 && t == 0xB5)
        || matches!(
            param_kind(codec, t),
            Some(ParamKind::Vps | ParamKind::Sps | ParamKind::Mpeg2Sequence)
        )
}

/// Image HEVC qui ne sert pas de référence aux délais suivants, et BLA sans RASL, d'après l'en-tête de sa
/// première tranche.
fn temporal([a, b]: [u8; 2]) -> (bool, bool) {
    let t = (a >> 1) & 0x3F;
    let discardable = b & 7 > 1 || matches!(t, 6..=9) || (t < 16 && t % 2 == 0);
    (discardable, matches!(t, 17 | 18))
}

/// Déclaration de la séquence en vigueur.
fn declared(cx: &SyntaxContext, sps: Option<u8>, shown: Option<u8>) -> Option<BufferDecl> {
    match &cx.ctx {
        Ctx::H264(c) => Some(avc(c.sps(sps?)?)),
        Ctx::Hevc(c) => {
            let sps = c.sps(sps?)?;
            Some(hevc(sps, c.vps(sps.vps_id), shown))
        }
        Ctx::Mpeg2(c) => {
            let s = c.sequence()?;
            Some(BufferDecl {
                facts: ma_mpeg2v::facts(s),
                timing: mpeg2_timing(s),
                tick: None,
                hrd: None,
                hrd_unreadable: false,
                fixed: None,
                pic_struct: false,
                mpeg1: s.mpeg1,
            })
        }
    }
}

fn tick(units: u32, scale: u32) -> Option<Rational> {
    Rational::reduced(units.into(), scale.into()).filter(|t| t.num > 0)
}

fn avc(sps: &ma_h264::Sps) -> BufferDecl {
    let vui = sps.vui.as_ref();
    let clock = vui.and_then(|v| v.timing);
    let hrds = [
        vui.and_then(|v| v.nal_hrd.as_ref()),
        vui.and_then(|v| v.vcl_hrd.as_ref()),
    ];
    let hrd = hrds.into_iter().flatten().next().map(|h| HrdDecl {
        delay_bits: h.cpb_removal_delay_length,
        decoding_units: false,
    });
    // SPS coupé dans un HRD, ou avant de dire s'il y en a un.
    let hrd_unreadable = !sps.complete && !vui.map_or(sps.vui_known, |v| v.hrd_known);
    BufferDecl {
        facts: ma_h264::facts(sps, None),
        timing: avc_timing(sps),
        tick: clock.and_then(|t| tick(t.num_units_in_tick, t.time_scale)),
        hrd: hrd.filter(|_| !hrd_unreadable),
        hrd_unreadable,
        // La contrainte vaut aussi entre deux séquences de même cadence fixe (§E.2.1).
        fixed: clock.filter(|t| t.fixed_frame_rate).map(|_| FixedRate {
            elemental: 1,
            across: true,
        }),
        pic_struct: vui.is_some_and(|v| v.pic_struct_present),
        mpeg1: false,
    }
}

fn hevc(sps: &ma_h265::Sps, vps: Option<&ma_h265::Vps>, shown: Option<u8>) -> BufferDecl {
    let vui = sps.vui.as_ref();
    let (own, shared) = (
        vui.and_then(|v| v.hrd.as_ref()),
        vps.and_then(|v| v.hrd.as_ref()),
    );
    // Celui dont viennent les débits des faits : le HRD du SPS, sinon celui du VPS.
    let present = |h: &&ma_h265::Hrd| h.nal || h.vcl;
    let usable = |h: &&ma_h265::Hrd| h.complete && present(h);
    let (hrd, clock) = match own.filter(usable) {
        Some(h) => (Some(h), vui.and_then(|v| v.timing)),
        None => (shared.filter(usable), vps.and_then(|v| v.timing)),
    };
    let mut any = [own, shared].into_iter().flatten();
    // Jeu coupé avant de dire s'il a un HRD.
    let unsaid = !sps.complete && !vui.map_or(sps.vui_known, |v| v.hrd_known)
        || shared.is_none() && vps.is_some_and(|v| !v.complete);
    BufferDecl {
        facts: ma_h265::facts_shown(sps, vps, None, shown),
        timing: hevc_timing(sps, vps, shown),
        tick: clock.and_then(|t| tick(t.num_units_in_tick, t.time_scale)),
        hrd: hrd.map(|h| HrdDecl {
            delay_bits: h.au_cpb_removal_delay_length,
            decoding_units: h.sub_pic_params,
        }),
        hrd_unreadable: hrd.is_none() && (unsaid || any.any(|h| !h.complete)),
        fixed: hrd.and_then(|h| {
            Some(FixedRate {
                elemental: h.picture_ticks?,
                across: h.fixed_across,
            })
        }),
        pic_struct: ma_h265::frame_field_info(sps),
        mpeg1: false,
    }
}
