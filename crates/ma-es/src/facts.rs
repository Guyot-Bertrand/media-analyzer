//! Faits typés d'une séquence ([`VideoFacts`], SHEET.FACT.01) : jeux de paramètres qu'active la
//! 1re tranche de sa 1re image, puis SEI et en-têtes de cette image. Jeux de paramètres actifs
//! d'une image ([`active_ids`]), pour délimiter les séquences.
//!
//! Une seule lecture de chaque champ : les crates des normes remplissent les faits déclarés
//! (`ma_h264::facts`, `ma_h265::facts`, `ma_mpeg2v::facts`) ; ici ne s'ajoutent que ceux de
//! l'image et du conteneur.

use ma_bits::Fast;
use ma_core::Codec;
use ma_core::facts::{FactId, FactUnit, VideoFacts};
use ma_core::hdr::{ContentLight, DoviConfig, Mastering};

use crate::startcode::{is_slice, unit_type};
use crate::syntax::{Ctx, Parsed, Prepared, StoredParam, SyntaxContext, param_kind, prepare};
use crate::units;

/// 1er octet d'une RPU Dolby Vision, après l'en-tête de NAL : les types 28 (H.264) et 62 (HEVC)
/// sont « non spécifiés », donc laissés à tout usage privé. Aucune norme publique ne le donne ;
/// `FFmpeg` (`dovi_rpudec.c`) l'exige aussi.
const RPU_PREFIX: u8 = 0x19;

/// Ce que l'image dit d'elle-même ; le 1er message lisible de chaque sorte gagne.
#[derive(Default)]
struct Seen {
    pic_struct: Option<u8>,
    mastering: Option<Mastering>,
    content_light: Option<ContentLight>,
    alternative_transfer: Option<u8>,
    hdr10plus: bool,
    dolby_vision: bool,
    delimiter: bool,
}

/// Les SEI utiles d'une image, mêmes champs dans les deux normes.
macro_rules! sei {
    ($seen:expr, $info:expr) => {{
        let (seen, info) = ($seen, $info);
        seen.pic_struct = seen.pic_struct.or(info.pic_struct);
        seen.mastering = seen.mastering.or(info.mastering);
        seen.content_light = seen.content_light.or(info.content_light);
        seen.alternative_transfer = seen.alternative_transfer.or(info.alternative_transfer);
        seen.hdr10plus |= info.hdr10plus;
    }};
}

/// Ce que le conteneur dit de la vidéo, par ordre de priorité décroissante après l'image
/// elle-même : SEI de sa configuration, puis boîtes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContainerHdr {
    /// Boîte `dvcC` ou `dvvC`, descripteur 0xB0 d'un PMT.
    pub dovi: Option<DoviConfig>,
    /// Boîtes `mdcv` et `clli`.
    pub mastering: Option<Mastering>,
    pub content_light: Option<ContentLight>,
    /// NAL SEI de l'enregistrement de configuration (`hvcC`) : valables pour tout le flux.
    pub sei: Vec<Vec<u8>>,
}

impl Seen {
    /// Volume de mastering, niveaux de lumière et transfert préféré d'un SEI de la configuration,
    /// s'ils ne sont pas déjà connus ; le reste ne vaut que pour l'image qui le porte.
    fn configured(&mut self, other: &Seen) {
        self.mastering = self.mastering.or(other.mastering);
        self.content_light = self.content_light.or(other.content_light);
        self.alternative_transfer = self.alternative_transfer.or(other.alternative_transfer);
    }

    /// `nal` : l'unité lue en `p`.
    fn unit(&mut self, p: &Parsed, nal: &[u8]) {
        match p {
            Parsed::H264(p) => match &p.unit {
                ma_h264::Unit::Sei(i) => sei!(self, i),
                ma_h264::Unit::Aud { .. } => self.delimiter = true,
                ma_h264::Unit::DolbyVision { .. } => {
                    self.dolby_vision |= nal.get(1) == Some(&RPU_PREFIX);
                }
                _ => {}
            },
            Parsed::Hevc(p) => match &p.unit {
                ma_h265::Unit::Sei(i) => sei!(self, i),
                ma_h265::Unit::Aud { .. } => self.delimiter = true,
                // Une unité 63 (couche d'amélioration) seule ne prouve rien.
                ma_h265::Unit::DolbyVision { rpu } => {
                    self.dolby_vision |= *rpu && nal.get(2) == Some(&RPU_PREFIX);
                }
                _ => {}
            },
            Parsed::Mpeg2(p) => {
                if let ma_mpeg2v::Unit::PictureCodingExtension {
                    picture_structure, ..
                } = p.unit
                {
                    self.pic_struct = self.pic_struct.or(Some(picture_structure));
                }
            }
        }
    }

    fn fill(self, f: &mut VideoFacts, container: &ContainerHdr) {
        let codec = f.codec();
        f.pic_struct = self.pic_struct;
        f.mastering = self.mastering.or(container.mastering);
        f.content_light = self.content_light.or(container.content_light);
        f.alternative_transfer = self.alternative_transfer;
        f.dynamic_hdr.hdr10plus = self.hdr10plus;
        f.dynamic_hdr.dolby_vision = self.dolby_vision;
        f.dynamic_hdr.dovi = container.dovi;
        f.delimiters = (codec != Codec::Mpeg2).then_some(self.delimiter);
        let (unit, field) = if codec == Codec::Mpeg2 {
            (FactUnit::PictureExtension, "picture_structure")
        } else {
            (FactUnit::Sei(1), "pic_struct")
        };
        let s = &mut f.sources;
        s.set_if(self.pic_struct.is_some(), FactId::PicStruct, unit, field);
        let origin = |in_sei: bool, n| {
            if in_sei {
                FactUnit::Sei(n)
            } else {
                FactUnit::Container
            }
        };
        s.set_if(
            f.mastering.is_some(),
            FactId::Mastering,
            origin(self.mastering.is_some(), 137),
            "max_display_mastering_luminance",
        );
        s.set_if(
            f.content_light.is_some(),
            FactId::ContentLight,
            origin(self.content_light.is_some(), 144),
            "max_content_light_level",
        );
        if container.dovi.is_some() {
            s.set(FactId::DynamicHdr, FactUnit::Container, "dv_profile");
        } else if self.hdr10plus {
            s.set(
                FactId::DynamicHdr,
                FactUnit::Sei(4),
                "application_identifier",
            );
        }
        f.deduce_hdr();
    }
}

/// Faits de la séquence en vigueur dans `cx`, activée par une tranche qui cite le PPS `pps_id` ;
/// `pic_struct` : celui de son image.
fn declared(cx: &SyntaxContext, pps_id: Option<u32>, pic_struct: Option<u8>) -> Option<VideoFacts> {
    let a = cx.activated_by(pps_id);
    Some(match &cx.ctx {
        Ctx::H264(c) => ma_h264::facts(c.sps(a.sps?)?, c.pps(a.pps?)),
        Ctx::Hevc(c) => {
            let sps = c.sps(a.sps?)?;
            ma_h265::facts_shown(sps, c.vps(sps.vps_id), c.pps(a.pps?), pic_struct)
        }
        Ctx::Mpeg2(c) => ma_mpeg2v::facts(c.sequence()?),
    })
}

/// Faits d'une séquence dont `first_au` est la 1re image : jeux `params` en vigueur avant sa 1re
/// unité (le `before` de [`crate::au_syntax`]), puis unités de l'image. `container` : ce que déclare
/// le conteneur (repli des SEI de l'image, configuration Dolby Vision). `None` si l'image n'est pas
/// interprétable ([`crate::AuSyntax::interpretable`]).
///
/// Paramètres : ceux que lit la 1re tranche. SEI : toutes celles de l'entrée (les unités Dolby
/// Vision et les SEI suffixes suivent les tranches).
#[must_use]
pub fn video_facts(
    codec: Codec,
    params: &[StoredParam<'_>],
    first_au: &[u8],
    container: &ContainerHdr,
) -> Option<VideoFacts> {
    let Prepared {
        mut cx,
        interpretable,
        ..
    } = prepare(codec, first_au, params);
    if !interpretable {
        return None;
    }
    let mut seen = Seen::default();
    let mut facts = None;
    for (_, u) in units(codec, first_au) {
        let t = unit_type(codec, u[0]);
        if is_slice(codec, t) {
            if facts.is_none() {
                let pps = cx.parse(u, true, &mut Fast).slice_pps();
                facts = Some(declared(&cx, pps, seen.pic_struct)?);
            }
        } else if facts.is_none() || param_kind(codec, t).is_none() {
            seen.unit(&cx.parse(u, true, &mut Fast), u);
        }
    }
    // MPEG-2 : une image sans tranche reste interprétable.
    let mut facts = match facts {
        Some(f) => f,
        None => declared(&cx, None, None)?,
    };
    for nal in container.sei.iter().filter(|n| !n.is_empty()) {
        let mut own = Seen::default();
        own.unit(&cx.parse(nal, true, &mut Fast), nal);
        seen.configured(&own);
    }
    seen.fill(&mut facts, container);
    Some(facts)
}

/// Identifiants des jeux de séquence actifs d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveIds {
    /// HEVC : VPS cité par le SPS.
    pub vps: Option<u8>,
    /// MPEG-2 : 0, le bloc de séquence.
    pub sps: u8,
}

/// Jeux de séquence qu'active la 1re tranche de `au`, sous les jeux `before` en vigueur avant sa
/// 1re unité ; `None` si sa 1re tranche est illisible, ou si le PPS qu'elle cite, ou le SPS de
/// ce PPS, n'est pas reçu.
#[must_use]
pub fn active_ids(codec: Codec, au: &[u8], before: &[StoredParam<'_>]) -> Option<ActiveIds> {
    let Prepared {
        activated,
        interpretable,
        ..
    } = prepare(codec, au, before);
    if codec == Codec::Mpeg2 {
        return interpretable.then_some(ActiveIds { vps: None, sps: 0 });
    }
    Some(ActiveIds {
        vps: activated.vps,
        sps: activated.sps.filter(|_| activated.found)?,
    })
}

/// VPS que cite le SPS HEVC `sps` (`sps_video_parameter_set_id`, 4 premiers bits après l'en-tête
/// de 2 octets) ; `None` s'il est coupé avant.
#[must_use]
pub fn sps_vps_id(sps: &[u8]) -> Option<u8> {
    sps.get(2).map(|b| b >> 4)
}
