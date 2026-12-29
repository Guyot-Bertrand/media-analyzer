//! Portée des règles : une règle qui n'a rien à comparer dans une séquence n'y est ni tenue ni
//! enfreinte. La fiche ne dit une ligne conforme que si une règle a vraiment comparé son fait.
//!
//! Les raisons qui dépendent du flux (perte, cadence inconnue…) sont dans [`crate::Checker::unjudged`] ;
//! ici, celles qui tiennent aux faits : le codec, le conteneur, une valeur absente, un profil dont la
//! norme ne limite pas ce fait.

use ma_core::Codec;
use ma_core::facts::{FactId, VideoFacts};

use crate::{ConfRule, SubFamily, Wrapping, dvb_formats, level, profile, rule};

/// PQ et HLG en H.273.
const PQ: u8 = 16;
const HLG: u8 = 18;

/// La règle `rule` compare-t-elle le fait `fact` d'une séquence décrite par `f`, transportée par
/// `wrapping` ? Faux si le fait n'est pas de ceux de la règle. Ne dit pas si elle a pu être jugée.
#[must_use]
pub fn judges(rule: &ConfRule, fact: FactId, f: &VideoFacts, wrapping: Wrapping) -> bool {
    let ts = wrapping == Wrapping::Ts;
    if !rule.facts.contains(&fact) || rule.def.id == rule::PROFILE_UNJUDGED.def.id {
        return false;
    }
    match rule.sub {
        SubFamily::Order => f.codec() != Codec::Mpeg2 && f.delimiters == Some(true),
        SubFamily::Profile => tools(rule, fact, f),
        SubFamily::Level => limits(rule, f),
        SubFamily::Output => order(rule, f),
        SubFamily::Systems => ts && systems(rule, fact, f),
        SubFamily::Dvb => ts && broadcast(rule, fact, f),
        SubFamily::Hdr => hdr(rule, f, wrapping),
    }
}

/// Le profil déclaré est de ceux dont les outils et les limites sont vérifiés ; faux :
/// `vid-profile-unjudged` le dit, et aucune règle de profil ni de niveau n'est jugée.
#[must_use]
pub fn knows_profile(f: &VideoFacts) -> bool {
    profile::is_judged(f)
}

fn tools(rule: &ConfRule, fact: FactId, f: &VideoFacts) -> bool {
    if !profile::is_judged(f) {
        return false;
    }
    let codec = f.codec();
    if rule.def.id == rule::PROFILE_CONSTRAINT.def.id {
        // Pour le niveau, le tier seul : HEVC sous le niveau 4.
        let tier = codec == Codec::Hevc
            && f.level
                .is_some_and(|l| l.idc < 120 && l.high_tier == Some(true));
        return codec != Codec::Mpeg2 && (fact == FactId::Profile || tier);
    }
    match (codec, fact) {
        (_, FactId::Profile | FactId::Chroma)
        | (Codec::H264, FactId::Scan)
        | (Codec::H264 | Codec::Hevc, FactId::BitDepth)
        | (Codec::Mpeg2, FactId::Aspect | FactId::FrameRate) => true,
        (Codec::H264, FactId::Entropy) => f.entropy.is_some(),
        (Codec::H264, FactId::References | FactId::OutputOrder) => profile::is_avc_intra(f),
        (Codec::Hevc, FactId::References) => level::is_still(f),
        // Seuls ces profils interdisent quelque chose à ces faits.
        (Codec::Hevc, FactId::Tiles) => f.tiles.is_some_and(|t| t.columns > 1 || t.rows > 1),
        _ => false,
    }
}

fn limits(rule: &ConfRule, f: &VideoFacts) -> bool {
    let codec = f.codec();
    // §A.4.2 de H.265 : ces limites ne valent pas pour un profil d'image fixe.
    let video = !level::is_still(f);
    let id = rule.def.id;
    let is = |r: &ConfRule| r.def.id == id;
    if is(&rule::LEVEL_SIZE) {
        true
    } else if is(&rule::LEVEL_RATE) {
        video && f.picture_rate.is_some()
    } else if is(&rule::LEVEL_DPB) {
        codec != Codec::Mpeg2
            && (f.references.dpb.is_some() || f.references.max_ref_frames.is_some())
    } else if is(&rule::LEVEL_HRD_RATE) {
        video && f.bit_rate.is_some()
    } else if is(&rule::LEVEL_HRD_CPB) {
        f.bit_rate.is_some()
    } else if is(&rule::LEVEL_MEASURED_RATE) {
        video
    } else if is(&rule::LEVEL_MV) {
        codec == Codec::H264 && f.log2_max_mv_vertical.is_some()
    } else if is(&rule::LEVEL_CODING) {
        codec == Codec::H264 && f.direct_8x8_inference.is_some()
    } else if is(&rule::LEVEL_TILES) {
        codec == Codec::Hevc && f.tiles.is_some()
    } else if is(&rule::LEVEL_SLICES) {
        codec == Codec::Hevc && video
    } else {
        // `LEVEL_CTB` : à partir du niveau 5.
        codec == Codec::Hevc && f.seq.ctb_size.is_some() && f.level.is_some_and(|l| l.idc >= 150)
    }
}

fn order(rule: &ConfRule, f: &VideoFacts) -> bool {
    let id = rule.def.id;
    if id == rule::OUTPUT_MPEG2_TEMPORAL_REFERENCE.def.id {
        // `low_delay` : une image trop grosse fait sauter des valeurs.
        return f.codec() == Codec::Mpeg2 && f.output.low_delay != Some(true);
    }
    // Le POC d'une IDR HEVC est toujours 0.
    let idr = f.codec() == Codec::H264 || id != rule::OUTPUT_IDR_POC.def.id;
    let bounded = f.output.max_reorder.is_some() || id != rule::OUTPUT_REORDER.def.id;
    f.codec() != Codec::Mpeg2 && idr && bounded
}

fn systems(rule: &ConfRule, fact: FactId, f: &VideoFacts) -> bool {
    match f.codec() {
        Codec::Mpeg2 => false,
        _ if rule.def.id == rule::SYS_AUD.def.id => true,
        Codec::H264 => matches!(fact, FactId::Profile | FactId::Level),
        // Le descripteur ne dit qu'une chose du transfert : PQ et HLG sont annoncés.
        Codec::Hevc => fact != FactId::Transfer || matches!(f.transfer, Some(PQ | HLG)),
    }
}

fn broadcast(rule: &ConfRule, fact: FactId, f: &VideoFacts) -> bool {
    let codec = f.codec();
    let id = rule.def.id;
    let is = |r: &ConfRule| r.def.id == id;
    if is(&rule::DVB_RAP_INDICATOR) {
        true
    } else if is(&rule::DVB_MPEG2_RAP) {
        codec == Codec::Mpeg2
    } else if is(&rule::DVB_FORMAT) {
        dvb_formats::compares(fact, f)
    } else if is(&rule::DVB_COLOUR) {
        dvb_formats::compares_colour(fact, f)
    } else if is(&rule::DVB_RANGE) {
        codec == Codec::Hevc
    } else if is(&rule::DVB_HLG_SEI) {
        codec == Codec::Hevc && f.transfer == Some(14)
    } else if is(&rule::DVB_CHROMA_LOC) {
        codec != Codec::Mpeg2 && f.seq.chroma == ma_core::Chroma::C420
    } else {
        // `DVB_RAP_INTERVAL`, `DVB_RAP_MEAN`, `DVB_RAP_PARAMS`.
        codec != Codec::Mpeg2
    }
}

fn hdr(rule: &ConfRule, f: &VideoFacts, wrapping: Wrapping) -> bool {
    if f.codec() == Codec::Mpeg2 {
        return false;
    }
    let id = rule.def.id;
    let is = |r: &ConfRule| r.def.id == id;
    let transfer = f.alternative_transfer.or(f.transfer);
    let dynamic = &f.dynamic_hdr;
    if is(&rule::HDR_PRIMARIES) {
        let proprietary = dynamic
            .dovi
            .map_or(dynamic.dolby_vision, |d| d.compatibility == 0);
        matches!(transfer, Some(PQ | HLG)) && !proprietary
    } else if is(&rule::HDR_10PLUS_WITHOUT_PQ) {
        dynamic.hdr10plus
    } else if is(&rule::HDR_DOVI_SIGNALLING) {
        // Un ES brut ne peut pas déclarer Dolby Vision : rien à lui reprocher, rien à en dire.
        wrapping != Wrapping::Raw && (dynamic.dovi.is_some() || dynamic.dolby_vision)
    } else if is(&rule::HDR_PQ_WITHOUT_METADATA) {
        f.transfer == Some(PQ)
    } else if is(&rule::HDR_FALL_OVER_CLL) {
        f.content_light
            .is_some_and(|c| c.max_cll != 0 && c.max_fall != 0)
    } else {
        // `HDR_CLL_OVER_MASTERING`.
        let known = f
            .mastering
            .and_then(ma_core::hdr::Mastering::known_max_luminance);
        known.is_some() && f.content_light.is_some_and(|c| c.max_cll != 0)
    }
}
