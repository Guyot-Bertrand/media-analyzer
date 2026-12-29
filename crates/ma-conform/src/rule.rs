//! Règles : déclaration, sous-familles, activation, et lien des règles de syntaxe aux faits.

use ma_core::facts::FactId;
use ma_core::{Codec, MsgDef, Severity};

use crate::messages as m;

/// Sous-famille de règles : une case des réglages, et la sous-famille des messages du rapport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubFamily {
    Order,
    Profile,
    Level,
    Output,
    Systems,
    Dvb,
    Hdr,
}

impl SubFamily {
    pub const ALL: [SubFamily; 7] = [
        SubFamily::Order,
        SubFamily::Profile,
        SubFamily::Level,
        SubFamily::Output,
        SubFamily::Systems,
        SubFamily::Dvb,
        SubFamily::Hdr,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            SubFamily::Order => "order",
            SubFamily::Profile => "profile",
            SubFamily::Level => "level",
            SubFamily::Output => "output",
            SubFamily::Systems => "systems",
            SubFamily::Dvb => "dvb",
            SubFamily::Hdr => "hdr",
        }
    }
}

/// Ce qu'il faut avoir lu pour juger une règle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Needs {
    /// Les paramètres de la séquence.
    Params,
    /// Les access units.
    Stream,
    /// Les deux : jugée sur les paramètres, puis complétée par le flux (règles « P, F »).
    Both,
}

/// Règle de conformité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfRule {
    pub def: MsgDef,
    pub sub: SubFamily,
    /// Faits que la règle peut juger ; vide : elle ne porte sur aucune ligne de la fiche.
    pub facts: &'static [FactId],
    pub needs: Needs,
    /// Clauses de référence ; celle d'un constat est dans son paramètre `clause`.
    pub clause: &'static str,
}

macro_rules! rule {
    ($(#[$doc:meta])* $name:ident, $def:ident, $sub:ident, $facts:expr, $needs:ident, $clause:literal) => {
        $(#[$doc])*
        pub static $name: ConfRule = ConfRule {
            def: m::$def,
            sub: SubFamily::$sub,
            facts: &$facts,
            needs: Needs::$needs,
            clause: $clause,
        };
    };
}

rule!(
    /// AUD ailleurs qu'en tête de l'access unit, ou en double.
    ORDER_AUD, ORDER_AUD, Order, [FactId::Delimiters], Stream,
    "H.264 §7.4.1.2.3, H.265 §7.4.2.4.4"
);
rule!(
    /// H.264 : la 1re slice d'une access unit ne commence pas l'image.
    ORDER_INCOMPLETE_AU, ORDER_INCOMPLETE_AU, Order, [], Stream, "H.264 §7.4.1.2.3"
);
rule!(
    /// Slice dont le PPS, ou le SPS de ce PPS, n'est pas encore reçu.
    ORDER_PARAM_UNAVAILABLE, ORDER_PARAM_UNAVAILABLE, Order, [], Stream,
    "H.264 §7.4.1.2.1, H.265 §7.4.2.4.2"
);
rule!(
    /// H.264 : `buffering_period` ailleurs qu'en 1er message de la 1re SEI.
    ORDER_BUFFERING_PERIOD, ORDER_BUFFERING_PERIOD, Order, [], Stream, "H.264 §7.4.1.2.3"
);
rule!(
    /// HEVC : unité de tête après la dernière slice.
    ORDER_PREFIX_LATE, ORDER_PREFIX_LATE, Order, [], Stream, "H.265 §7.4.2.4.4"
);
rule!(
    /// HEVC : unité de queue avant la 1re slice.
    ORDER_SUFFIX_EARLY, ORDER_SUFFIX_EARLY, Order, [], Stream, "H.265 §7.4.2.4.4"
);
rule!(
    /// Unité après la fin de séquence ou de flux dans la même access unit.
    ORDER_END, ORDER_END, Order, [], Stream, "H.264 §7.4.1.2.3, H.265 §7.4.2.4.4"
);
rule!(
    /// MPEG-2 : extension obligatoire absente après son en-tête.
    ORDER_MPEG2_EXTENSION, ORDER_MPEG2_EXTENSION, Order, [], Stream, "H.262 §6.2.2"
);
rule!(
    /// MPEG-2 : en-tête de séquence mal placé ou absent.
    ORDER_MPEG2_SEQUENCE, ORDER_MPEG2_SEQUENCE, Order, [], Stream, "H.262 §6.1.1"
);
rule!(
    /// Outil interdit par le profil déclaré.
    PROFILE_TOOL, PROFILE_TOOL, Profile,
    [
        FactId::Profile,
        FactId::Scan,
        FactId::Aspect,
        FactId::FrameRate,
        FactId::Chroma,
        FactId::BitDepth,
        FactId::Entropy,
        FactId::References,
        FactId::Tiles,
        FactId::OutputOrder,
    ],
    Both, "H.264 §A.2, H.265 §A.3, H.262 §8.2"
);
rule!(
    /// Drapeau de contrainte ou de compatibilité que le flux contredit.
    PROFILE_CONSTRAINT, PROFILE_CONSTRAINT, Profile, [FactId::Profile, FactId::Level], Both,
    "H.264 §7.4.2.1.1, H.265 §7.4.4"
);
rule!(
    /// Profil ou niveau non jugé : une information, jamais un verdict de conformité.
    PROFILE_UNJUDGED, PROFILE_UNJUDGED, Profile, [FactId::Profile, FactId::Level], Params,
    "H.264 §A.2, H.265 §A.3, H.262 §8"
);

// Toutes portent aussi sur la ligne du niveau ; un constat cite le fait mesuré à l'aune du niveau.
rule!(
    /// Surface, largeur ou hauteur de l'image.
    LEVEL_SIZE, LEVEL_SIZE, Level, [FactId::Size, FactId::Level], Params,
    "H.264 §A.3, H.265 §A.4.1, H.262 §8.5"
);
rule!(
    /// Macroblocs, échantillons ou images par seconde. H.264 et HEVC : cadence déclarée, que les
    /// temps de décodage confirment.
    LEVEL_RATE, LEVEL_RATE, Level, [FactId::FrameRate, FactId::Level], Both,
    "H.264 §A.3, H.265 §A.4.2, H.262 §8.5"
);
rule!(
    /// Taille du DPB, ou nombre de références.
    LEVEL_DPB, LEVEL_DPB, Level, [FactId::References, FactId::Level], Params,
    "H.264 §A.3, H.265 §A.4.2"
);
rule!(
    /// Débit déclaré.
    LEVEL_HRD_RATE, LEVEL_HRD_RATE, Level, [FactId::Bitrate, FactId::Level], Params,
    "H.264 §A.3, H.265 §A.4.2, H.262 §8.5"
);
rule!(
    /// Tampon déclaré : CPB ou VBV.
    LEVEL_HRD_CPB, LEVEL_HRD_CPB, Level, [FactId::Bitrate, FactId::Level], Params,
    "H.264 §A.3, H.265 §A.4.1, H.262 §8.5"
);
rule!(
    /// H.264 : étendue verticale des vecteurs annoncée au-delà de celle du niveau. Une information :
    /// `log2_max_mv_length_vertical` n'est qu'un majorant (§E.2.1, 15 par défaut), et un flux qui
    /// l'annonce large reste conforme si ses vecteurs tiennent dans le niveau.
    LEVEL_MV, LEVEL_MV, Level, [FactId::Level], Params, "H.264 §A.3, §E.2.1"
);
rule!(
    /// H.264 : entrelacé, ou vecteurs du mode direct par bloc de 4 × 4, à un niveau qui l'interdit.
    LEVEL_CODING, LEVEL_CODING, Level, [FactId::Level, FactId::Scan], Params,
    "H.264 §A.3.3.2, table A-4, §A.3.3.3, table A-5"
);
rule!(
    /// HEVC : colonnes ou rangées de tuiles.
    LEVEL_TILES, LEVEL_TILES, Level, [FactId::Tiles, FactId::Level], Params, "H.265 §A.4.1"
);
rule!(
    /// HEVC : segments de slice par image.
    LEVEL_SLICES, LEVEL_SLICES, Level, [FactId::Level], Stream, "H.265 §A.4.2"
);
rule!(
    /// HEVC : CTB de 16 interdit dès le niveau 5.
    LEVEL_CTB, LEVEL_CTB, Level, [FactId::Level], Params, "H.265 §A.4.1"
);
rule!(
    /// Débit mesuré sur une seconde, au-delà de la limite NAL (MPEG-2 : du VBV).
    LEVEL_MEASURED_RATE, LEVEL_MEASURED_RATE, Level, [FactId::Bitrate, FactId::Level], Stream,
    "H.264 §A.3, H.265 §A.4.2, H.262 §8.5"
);

// Ordre de sortie.
rule!(
    /// POC d'une IDR différent de 0.
    OUTPUT_IDR_POC, OUTPUT_IDR_POC, Output, [FactId::OutputOrder], Stream, "H.264 §8.2.1"
);
rule!(
    /// Deux images du même ordre ont le même POC.
    OUTPUT_DUPLICATE_POC, OUTPUT_DUPLICATE_POC, Output, [FactId::OutputOrder], Stream,
    "H.264 §8.2.1, H.265 §8.3.1"
);
rule!(
    /// Plus d'images réordonnées que le SPS n'en déclare.
    OUTPUT_REORDER, OUTPUT_REORDER, Output, [FactId::OutputOrder], Stream,
    "H.264 §E.2.1, H.265 §7.4.3.2.1"
);
rule!(
    /// L'ordre des PTS n'est pas celui des POC.
    OUTPUT_PTS_ORDER, OUTPUT_PTS_ORDER, Output, [FactId::OutputOrder], Stream,
    "H.264 §C.4.5.3, H.265 §C.5.2.4"
);
rule!(
    /// MPEG-2 : `temporal_reference` ne suit pas l'ordre d'affichage.
    OUTPUT_MPEG2_TEMPORAL_REFERENCE, OUTPUT_MPEG2_TEMPORAL_REFERENCE, Output,
    [FactId::OutputOrder], Stream, "H.262 §6.3.9"
);

// Cohérence HDR.
rule!(
    /// `MaxFALL` au-delà de `MaxCLL`.
    HDR_FALL_OVER_CLL, HDR_FALL_OVER_CLL, Hdr, [FactId::ContentLight], Params,
    "H.264 §D.2.31, H.265 §D.3.35"
);
rule!(
    /// PQ ou HLG sans primaires BT.2020.
    HDR_PRIMARIES, HDR_PRIMARIES, Hdr, [FactId::Primaries], Params, "BT.2100"
);
rule!(
    /// HDR10+ sans transfert PQ.
    HDR_10PLUS_WITHOUT_PQ, HDR_10PLUS_WITHOUT_PQ, Hdr, [FactId::DynamicHdr], Params,
    "SMPTE ST 2094-40"
);
rule!(
    /// Unité Dolby Vision que le conteneur ne déclare pas, ou l'inverse.
    HDR_DOVI_SIGNALLING, HDR_DOVI_SIGNALLING, Hdr, [FactId::DynamicHdr], Stream, "Dolby Vision"
);
rule!(
    /// `MaxCLL` au-delà de la luminance de l'écran de mastering : permis.
    HDR_CLL_OVER_MASTERING, HDR_CLL_OVER_MASTERING, Hdr, [FactId::ContentLight], Params,
    "H.264 §D.2.31, H.265 §D.3.35"
);
rule!(
    /// PQ sans métadonnée statique : permis.
    HDR_PQ_WITHOUT_METADATA, HDR_PQ_WITHOUT_METADATA, Hdr, [FactId::HdrNature], Params,
    "H.264 §7.4.2.3, ETSI TS 101 154 §5.14.4.4.3"
);

// Transport en TS.
rule!(
    /// Access unit H.264 ou HEVC sans AUD.
    SYS_AUD, SYS_AUD, Systems, [FactId::Delimiters], Stream, "H.222.0 §2.14.1, §2.17.1"
);
rule!(
    /// Descripteur vidéo de la PMT que le SPS contredit.
    SYS_DESCRIPTOR, SYS_DESCRIPTOR, Systems,
    [FactId::Profile, FactId::Level, FactId::Scan, FactId::Transfer], Params,
    "H.222.0 §2.6.64, §2.6.95"
);

// DVB, ETSI TS 101 154 (édition : `dvb::EDITION`).
rule!(
    /// H.264 et HEVC : plus de 5 s sans point d'accès.
    DVB_RAP_INTERVAL, DVB_RAP_INTERVAL, Dvb, [FactId::RapInterval], Stream,
    "ETSI TS 101 154 §5.5.5.1, §5.14.1.8.1"
);
rule!(
    /// H.264 et HEVC : intervalle moyen de plus de 2 s.
    DVB_RAP_MEAN, DVB_RAP_MEAN, Dvb, [FactId::RapInterval], Stream,
    "ETSI TS 101 154 §5.5.5.1, §5.14.1.8.1"
);
rule!(
    /// MPEG-2 : plus de 500 ms sans en-tête de séquence suivi d'une image I.
    DVB_MPEG2_RAP, DVB_MPEG2_RAP, Dvb, [FactId::RapInterval], Stream, "ETSI TS 101 154 §5.1.7"
);
rule!(
    /// `random_access_indicator` à 0 sur un point d'accès.
    DVB_RAP_INDICATOR, DVB_RAP_INDICATOR, Dvb, [FactId::RandomAccess], Stream,
    "ETSI TS 101 154 §4.1.5.1"
);
rule!(
    /// Image annoncée comme point d'accès, sans tous ses jeux de paramètres.
    DVB_RAP_PARAMS, DVB_RAP_PARAMS, Dvb, [FactId::RandomAccess], Stream,
    "ETSI TS 101 154 §3.1, §5.14.1.8.0"
);
rule!(
    /// Paramètres hors de tous les ensembles admis.
    DVB_FORMAT, DVB_FORMAT, Dvb,
    [
        FactId::Profile,
        FactId::Level,
        FactId::Size,
        FactId::FrameRate,
        FactId::Aspect,
        FactId::Scan,
        FactId::BitDepth,
    ],
    Params, "ETSI TS 101 154 §5.1 à §5.7, §5.14.1 à §5.14.4, §5.14.6"
);
rule!(
    /// Description de couleur absente, ou valeurs non admises.
    DVB_COLOUR, DVB_COLOUR, Dvb, [FactId::Primaries, FactId::Transfer, FactId::Matrix], Params,
    "ETSI TS 101 154 §5.2.5, §5.4.5, §5.6.2.1, §5.6.3.1, §5.7.1.3, §5.14.1.5.3 à §5.14.4.4"
);
rule!(
    /// HEVC en plage complète.
    DVB_RANGE, DVB_RANGE, Dvb, [FactId::Range], Params, "ETSI TS 101 154 §5.14.1.5.2"
);
rule!(
    /// HLG10 sans sa SEI `alternative_transfer_characteristics` à un point d'accès.
    DVB_HLG_SEI, DVB_HLG_SEI, Dvb, [FactId::Transfer], Stream, "ETSI TS 101 154 §5.14.4.4.2.1"
);
rule!(
    /// Position de la chroma absente ou déconseillée.
    DVB_CHROMA_LOC, DVB_CHROMA_LOC, Dvb, [FactId::ChromaLoc], Params,
    "ETSI TS 101 154 §5.5.3.3, §5.14.1.5.4"
);

/// Toutes les règles.
pub const RULES: &[&ConfRule] = &[
    &ORDER_AUD,
    &ORDER_INCOMPLETE_AU,
    &ORDER_PARAM_UNAVAILABLE,
    &ORDER_BUFFERING_PERIOD,
    &ORDER_PREFIX_LATE,
    &ORDER_SUFFIX_EARLY,
    &ORDER_END,
    &ORDER_MPEG2_EXTENSION,
    &ORDER_MPEG2_SEQUENCE,
    &PROFILE_TOOL,
    &PROFILE_CONSTRAINT,
    &PROFILE_UNJUDGED,
    &LEVEL_SIZE,
    &LEVEL_RATE,
    &LEVEL_DPB,
    &LEVEL_HRD_RATE,
    &LEVEL_HRD_CPB,
    &LEVEL_MV,
    &LEVEL_CODING,
    &LEVEL_TILES,
    &LEVEL_SLICES,
    &LEVEL_CTB,
    &LEVEL_MEASURED_RATE,
    &OUTPUT_IDR_POC,
    &OUTPUT_DUPLICATE_POC,
    &OUTPUT_REORDER,
    &OUTPUT_PTS_ORDER,
    &OUTPUT_MPEG2_TEMPORAL_REFERENCE,
    &HDR_FALL_OVER_CLL,
    &HDR_PRIMARIES,
    &HDR_10PLUS_WITHOUT_PQ,
    &HDR_DOVI_SIGNALLING,
    &HDR_CLL_OVER_MASTERING,
    &HDR_PQ_WITHOUT_METADATA,
    &SYS_AUD,
    &SYS_DESCRIPTOR,
    &DVB_RAP_INTERVAL,
    &DVB_RAP_MEAN,
    &DVB_MPEG2_RAP,
    &DVB_RAP_INDICATOR,
    &DVB_RAP_PARAMS,
    &DVB_FORMAT,
    &DVB_COLOUR,
    &DVB_RANGE,
    &DVB_HLG_SEI,
    &DVB_CHROMA_LOC,
];

/// Messages de la crate, vérifiés contre `locales/{fr,en}/engine.ftl`.
pub const MESSAGES: &[MsgDef] = &[
    m::ORDER_AUD,
    m::ORDER_INCOMPLETE_AU,
    m::ORDER_PARAM_UNAVAILABLE,
    m::ORDER_BUFFERING_PERIOD,
    m::ORDER_PREFIX_LATE,
    m::ORDER_SUFFIX_EARLY,
    m::ORDER_END,
    m::ORDER_MPEG2_EXTENSION,
    m::ORDER_MPEG2_SEQUENCE,
    m::PROFILE_TOOL,
    m::PROFILE_CONSTRAINT,
    m::PROFILE_UNJUDGED,
    m::LEVEL_SIZE,
    m::LEVEL_RATE,
    m::LEVEL_DPB,
    m::LEVEL_HRD_RATE,
    m::LEVEL_HRD_CPB,
    m::LEVEL_MV,
    m::LEVEL_CODING,
    m::LEVEL_TILES,
    m::LEVEL_SLICES,
    m::LEVEL_CTB,
    m::LEVEL_MEASURED_RATE,
    m::OUTPUT_IDR_POC,
    m::OUTPUT_DUPLICATE_POC,
    m::OUTPUT_REORDER,
    m::OUTPUT_PTS_ORDER,
    m::OUTPUT_MPEG2_TEMPORAL_REFERENCE,
    m::HDR_FALL_OVER_CLL,
    m::HDR_PRIMARIES,
    m::HDR_10PLUS_WITHOUT_PQ,
    m::HDR_DOVI_SIGNALLING,
    m::HDR_CLL_OVER_MASTERING,
    m::HDR_PQ_WITHOUT_METADATA,
    m::SYS_AUD,
    m::SYS_DESCRIPTOR,
    m::DVB_RAP_INTERVAL,
    m::DVB_RAP_MEAN,
    m::DVB_MPEG2_RAP,
    m::DVB_RAP_INDICATOR,
    m::DVB_RAP_PARAMS,
    m::DVB_FORMAT,
    m::DVB_COLOUR,
    m::DVB_RANGE,
    m::DVB_HLG_SEI,
    m::DVB_CHROMA_LOC,
];

/// Gravité d'une règle : une obligation non tenue est une erreur ; un débit mesuré n'en prouve pas
/// une, le CPB lissant les pointes ; les métadonnées HDR se contredisent sans enfreindre la norme.
/// DVB : une recommandation non suivie est un avertissement, selon le codec et la cause.
pub(crate) fn severity(rule: &ConfRule, codec: Codec, cause: &str) -> Severity {
    const INFO: [&str; 4] = [
        m::PROFILE_UNJUDGED.id,
        m::LEVEL_MV.id,
        m::HDR_CLL_OVER_MASTERING.id,
        m::HDR_PQ_WITHOUT_METADATA.id,
    ];
    let id = rule.def.id;
    // TS 101 154 §4.1.5.1, §5.5.3.3 et §5.14.1.5.4.
    let advice = [m::DVB_RAP_MEAN.id, m::DVB_MPEG2_RAP.id].contains(&id)
        || (id == m::DVB_RAP_INDICATOR.id && codec == Codec::Mpeg2)
        || (id == m::DVB_CHROMA_LOC.id && (codec == Codec::H264 || cause == "type"));
    if INFO.contains(&id) {
        Severity::Info
    } else if advice || id == m::LEVEL_MEASURED_RATE.id || rule.sub == SubFamily::Hdr {
        Severity::Warning
    } else {
        Severity::Error
    }
}

/// Sous-familles actives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enabled([bool; SubFamily::ALL.len()]);

impl Default for Enabled {
    /// Toutes, sauf [`SubFamily::Dvb`].
    fn default() -> Self {
        Enabled::none()
            .with(SubFamily::Order, true)
            .with(SubFamily::Profile, true)
            .with(SubFamily::Level, true)
            .with(SubFamily::Output, true)
            .with(SubFamily::Systems, true)
            .with(SubFamily::Hdr, true)
    }
}

impl Enabled {
    #[must_use]
    pub fn none() -> Enabled {
        Enabled([false; SubFamily::ALL.len()])
    }

    #[must_use]
    pub fn with(mut self, sub: SubFamily, on: bool) -> Enabled {
        self.0[sub as usize] = on;
        self
    }

    #[must_use]
    pub fn has(self, sub: SubFamily) -> bool {
        self.0[sub as usize]
    }
}

/// Fait dont une règle de syntaxe (`syn-*`) juge le champ (P4) ; `None` : règle de structure, ou
/// champ qui n'est l'origine d'aucun fait.
#[must_use]
pub fn fact_of_syntax_rule(id: &str) -> Option<FactId> {
    Some(match id {
        "syn-hevc-sps-size" | "syn-mpeg2-seq-size" => FactId::Size,
        "syn-h264-sps-crop" | "syn-hevc-sps-conf-win" => FactId::Crop,
        "syn-h264-vui-aspect-ratio" | "syn-mpeg2-aspect-ratio" => FactId::Aspect,
        "syn-h264-vui-timing" | "syn-hevc-vui-timing" | "syn-mpeg2-frame-rate" => FactId::FrameRate,
        "syn-mpeg2-picture-structure" => FactId::PicStruct,
        "syn-h264-sps-poc-type"
        | "syn-h264-sps-poc-lsb-bits"
        | "syn-h264-sps-poc-cycle"
        | "syn-hevc-sps-poc-lsb-bits" => FactId::OutputOrder,
        // L'octet des drapeaux de contrainte, dont les deux derniers bits sont réservés.
        "syn-h264-sps-reserved-zero" | "syn-mpeg2-profile-level" => FactId::Profile,
        "syn-h264-sps-chroma-format" | "syn-hevc-sps-chroma-format" | "syn-mpeg2-chroma-format" => {
            FactId::Chroma
        }
        "syn-h264-sps-bit-depth" | "syn-hevc-sps-bit-depth" => FactId::BitDepth,
        "syn-h264-sps-ref-frames" => FactId::References,
        "syn-hevc-pps-tiles" => FactId::Tiles,
        "syn-h264-hrd-cpb-cnt" | "syn-hevc-hrd-cpb-cnt" => FactId::Bitrate,
        _ => return None,
    })
}
