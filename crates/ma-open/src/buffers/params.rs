//! Paramètres des modèles, tirés de ce que la séquence déclare et des tables de niveaux.

use ma_buffer::messages::Reason;
use ma_buffer::{
    AvcLimits, CpbParams, HevcLimits, HrdTest, Mpeg2Limits, NoModel, TstdParams, VbvParams,
};
use ma_conform::hbr_factor;
use ma_conform::tables::{h264_limits, h265_cpb_factors, h265_limits, mpeg2_limits};
use ma_core::descriptors::TimingDescriptors;
use ma_core::facts::{DeclaredRate, HrdRate, VideoFacts};
use ma_core::{Chroma, Codec, Interp, Rational, UnjudgedWhy};
use ma_es::BufferDecl;

/// Débit et taille de CPB par défaut du niveau, en bits (H.264 §E.2.2, H.265 §E.3.3).
type Level = (u64, u64);

/// Ce que la PMT dit d'une image.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Declared {
    pub timing: TimingDescriptors,
    /// Des images fixes sont annoncées ; `None` : rien ne dit s'il y en a.
    pub still: Option<bool>,
}

impl Declared {
    /// Les octets passent de MB à EB selon un HRD NAL.
    pub(super) fn managed(self, codec: Codec) -> bool {
        match codec {
            Codec::H264 => self.timing.avc.is_some_and(|d| d.hrd_management_valid),
            Codec::Hevc => self.timing.hevc.is_some_and(|d| d.hrd_management_valid),
            Codec::Mpeg2 => false,
        }
    }

    /// Test du HRD qui date ces octets : le dernier CPB en H.264, celui du descripteur en HEVC.
    pub(super) fn test(self, facts: &VideoFacts) -> Option<HrdTest> {
        let (nal, _) = rates(facts);
        let index = match facts.codec() {
            Codec::H264 => nal.len().checked_sub(1)?,
            _ => target(self.timing).unwrap_or(0),
        };
        let test = HrdTest {
            nal: true,
            index: u8::try_from(index).ok()?,
        };
        (index < nal.len()).then_some(test)
    }
}

fn target(d: TimingDescriptors) -> Option<usize> {
    d.hevc.and_then(|d| d.target_schedule_idx).map(usize::from)
}

/// Débits du HRD, NAL puis VCL.
pub(super) fn rates(facts: &VideoFacts) -> (&[HrdRate], &[HrdRate]) {
    match &facts.bit_rate {
        Some(DeclaredRate::Hrd { nal, vcl }) => (nal, vcl),
        _ => (&[], &[]),
    }
}

struct Avc {
    max_br: u64,
    max_cpb: u64,
    level: Level,
}

fn avc(f: &VideoFacts) -> Result<Avc, Reason> {
    let (p, level) = f.profile.zip(f.level).ok_or(NoModel::UnknownLevel)?;
    let set3 = p.compat & 0x10 != 0;
    let Some(l) = h264_limits(level.idc, set3, p.idc) else {
        // Le niveau 4.0 vaut dans tous les profils connus.
        return Err(if h264_limits(40, set3, p.idc).is_none() {
            Reason::UnknownProfile
        } else {
            NoModel::UnknownLevel.into()
        });
    };
    let (max_br, max_cpb) = (u64::from(l.max_br), u64::from(l.max_cpb));
    let factor = u64::from(l.nal_factor);
    Ok(Avc {
        max_br,
        max_cpb,
        level: (factor * max_br, factor * max_cpb),
    })
}

struct Hevc {
    vcl_rate: u64,
    level: Level,
}

fn hevc(f: &VideoFacts) -> Result<Hevc, Reason> {
    let (p, level) = f.profile.zip(f.level).ok_or(NoModel::UnknownLevel)?;
    let Interp::Name(name) = f.seq.profile else {
        return Err(Reason::UnknownProfile);
    };
    let (vcl, nal) = h265_cpb_factors(name).ok_or(Reason::UnknownProfile)?;
    let l = h265_limits(level.idc, level.high_tier == Some(true)).ok_or(NoModel::UnknownLevel)?;
    // Le tier High n'a pas de limite sous le niveau 4.
    let (br, cpb) = l.max_br.zip(l.max_cpb).ok_or(NoModel::LevelLimit)?;
    let (br, cpb) = (u64::from(br) * u64::from(hbr_factor(&p)), u64::from(cpb));
    Ok(Hevc {
        vcl_rate: u64::from(vcl) * br,
        level: (u64::from(nal) * br, u64::from(nal) * cpb),
    })
}

/// Débit et taille du CPB estimé, faute de HRD.
pub(super) fn level(f: &VideoFacts) -> Result<Level, Reason> {
    match f.codec() {
        Codec::H264 => avc(f).map(|l| l.level),
        Codec::Hevc => hevc(f).map(|l| l.level),
        Codec::Mpeg2 => Err(NoModel::UnknownLevel.into()),
    }
}

/// T-STD d'une séquence. `trick` : mode « trick », par fuite. `delay` : l'image porte un vrai `vbv_delay`.
pub(super) fn tstd(
    d: &BufferDecl,
    pmt: Declared,
    trick: bool,
    delay: bool,
) -> Result<TstdParams, Reason> {
    let f = &d.facts;
    if d.mpeg1 {
        return Err(Reason::Mpeg1);
    }
    if d.hrd_unreadable {
        // Débit et taille déclarés, mais inconnus : ceux du niveau accuseraient à tort.
        return Err(UnjudgedWhy::Unreadable.into());
    }
    let low_delay = d.timing.low_delay;
    let managed = pmt.managed(f.codec()) && !trick;
    let (nal, _) = rates(f);
    Ok(match f.codec() {
        Codec::H264 => {
            let l = avc(f)?;
            let last = nal.last();
            TstdParams::avc(&AvcLimits {
                max_br: l.max_br,
                max_cpb: l.max_cpb,
                bit_rate: last.map_or(l.level.0, |r| r.bit_rate),
                cpb_size: last.map(|r| r.cpb_size),
                hrd_managed: managed,
                low_delay,
                still: pmt.still == Some(true),
            })?
        }
        Codec::Hevc => {
            let l = hevc(f)?;
            TstdParams::hevc(&HevcLimits {
                nal_rate: l.level.0,
                vcl_rate: l.vcl_rate,
                nal_cpb: l.level.1,
                default_rate: l.level.0,
                cpbs: nal,
                target: target(pmt.timing),
                hrd_managed: managed,
                low_delay,
                still: pmt.still == Some(true),
            })?
        }
        Codec::Mpeg2 => {
            let idc = f.level.ok_or(NoModel::UnknownLevel)?.idc;
            let chroma = if f.seq.chroma == Chroma::C420 { 1 } else { 2 };
            let l = mpeg2_limits(idc, chroma).ok_or(NoModel::UnknownLevel)?;
            let (declared_rate, vbv_size) = vbv_rate(f);
            TstdParams::mpeg2(&Mpeg2Limits {
                max_rate: l.max_bit_rate.into(),
                max_vbv: l.max_vbv.into(),
                vbv_size,
                declared_rate,
                high: high(idc),
                vbv_delay: delay && !trick && pmt.timing.std.is_some_and(|s| !s.leak_valid),
                low_delay,
                still: pmt.still == Some(true),
            })?
        }
    })
}

/// Niveaux High, High-1440 et `HighP` (H.262, tableaux 8-3 et 8-4) ; 4:2:2 : 0x82 seulement.
fn high(profile_and_level: u8) -> bool {
    if profile_and_level & 0x80 == 0 {
        profile_and_level & 0x0F < 8
    } else {
        profile_and_level == 0x82
    }
}

/// Débit, puis taille.
fn vbv_rate(f: &VideoFacts) -> (u64, u64) {
    match f.bit_rate {
        Some(DeclaredRate::Vbv { bit_rate, buffer }) => (bit_rate, buffer),
        _ => (0, 0),
    }
}

/// Un test par CPB déclaré ; vide : aucun HRD lisible.
pub(super) fn cpbs(d: &BufferDecl) -> Vec<CpbParams> {
    let Some(hrd) = d.hrd else {
        return Vec::new();
    };
    let (nal, vcl) = rates(&d.facts);
    let of = |nal: bool, all: &[HrdRate]| -> Vec<CpbParams> {
        (0u8..)
            .zip(all)
            .map(|(index, &rate)| CpbParams {
                test: HrdTest { nal, index },
                rate,
                tick: d.tick,
                delay_bits: hrd.delay_bits,
                low_delay: d.facts.low_delay_hrd == Some(true),
            })
            .collect()
    };
    [of(true, nal), of(false, vcl)].concat()
}

pub(super) fn vbv(d: &BufferDecl) -> Result<VbvParams, Reason> {
    if d.mpeg1 {
        return Err(Reason::Mpeg1);
    }
    let (rate, size_bits) = vbv_rate(&d.facts);
    Ok(VbvParams {
        size_bits,
        rate,
        low_delay: d.timing.low_delay,
        picture: picture(d).ok_or(NoModel::NoClock)?,
    })
}

/// Durée déclarée d'une image, en secondes.
pub(super) fn picture(d: &BufferDecl) -> Option<Rational> {
    let r = d.facts.picture_rate?;
    Rational::reduced(r.den.into(), r.num.into()).filter(|t| t.num > 0)
}
