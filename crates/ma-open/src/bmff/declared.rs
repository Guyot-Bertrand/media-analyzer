//! Ce que le MP4 déclare comparé à ce que le flux mesure (M8c, MP4.DECL.01 à 05) : famille `Mp4`,
//! sous-famille [`SubFamily::Declared`]. Les comparaisons se font pendant l'indexation, là où les
//! données sont déjà là (décision C3 de M8c) ; jamais de passe en plus sur le `mdat`.
//!
//! Points d'accès (MP4.DECL.01) : chaque échantillon vidéo indexé dont l'AU a été lue
//! ([`DeclSeen::rap`] `Some`) est comparé à son drapeau synchrone. La boîte qui déclare ce drapeau
//! est `stss` (MP4 non fragmenté ; `stbl` si `stss` est absente : tout est synchrone), sinon celle
//! que donne [`ma_bmff::Traf::flag_source`] (`trun`, `tfhd`, `trex`). Un `trex` est dans l'init :
//! son chemin (`moov/mvex/trex[k]`) et son offset sont ceux de l'init en vigueur, lu dans la même
//! ressource (variante HLS : octets virtuels de la variante ; fragment rouvert avec un init
//! désigné : l'init est la 1re partie de la variante d'un seul segment).
//!
//! Un message par (période, piste, message, `field`), avec le compte et la 1re occurrence
//! (`sample`, image) : un fMP4 de 40 000 fragments faux n'en lève qu'un.
//!
//! Configuration et image (MP4.DECL.02 et 03) : chaque entrée d'échantillon vidéo lisible (H.264,
//! HEVC, MPEG-2, non chiffrée) a un **SPS de référence** : le 1er SPS de sa configuration
//! (`avcC`/`hvcC`, VPS compris) ; sans lui (`avc3`/`hev1` vides), le 1er SPS du flux vu pour un
//! échantillon de l'entrée ; MPEG-2 : le 1er `sequence_header` du flux. Ses déclarations
//! ([`ma_es::stream_decl`]) sont comparées, dès qu'il est connu (au `moov` dans le cas courant),
//! à l'en-tête de la configuration (`mp4-decl-config-field`), aux dimensions de l'entrée et à la
//! taille d'affichage du `tkhd` (`mp4-decl-dims`), à `pasp` (`mp4-decl-pasp`) et à `colr`
//! (`mp4-decl-colr`), chacun seulement si les deux côtés existent. Un jeu **du flux** de même
//! genre et identifiant qu'un jeu de la configuration et d'octets différents lève un
//! `mp4-decl-param-set` par champ de [`ma_es::param_diff`], compté par occurrence.
//!
//! MPEG-2 : dimensions de l'entrée et hauteur d'affichage seulement. Le flux déclare un DAR, pas
//! de SAR : ni `pasp`, ni largeur d'affichage du `tkhd` (une SAR de 1:1 ferait signaler un
//! `tkhd` anamorphose correct, 1024 × 576 pour un 720 × 576 en 16:9), ni `colr`.
//!
//! Décision C3 : ce qui vient d'un jeu du flux (jeu différent de la configuration, SPS de
//! référence lu dans le flux) attend la publication de l'image de l'échantillon qui le porte
//! ([`DeclaredChecker::publish`]) ; une indexation arrêtée ne rend que ce qui a été indexé.
//! Constats de valeurs gardés au plus [`MAX_VALS`] (`mp4-decl-limit`).
//!
//! Les entrées sont celles de la piste indexée : un nouvel init remplace les déclarations des
//! entrées que la passe lui rapporte ([`DeclaredChecker::map_entries`]), SPS de référence
//! compris ; un échantillon d'un init est toujours comparé à la configuration de sa propre
//! entrée (point d'attention 1 de M8c).
//!
//! Durées (MP4.DECL.04), pistes du 1er film : l'**image** d'une piste est sa durée
//! d'échantillon la plus fréquente (vidéo : une image ; audio : une trame). MP4 non fragmenté,
//! dès les tables lues ([`DeclaredChecker::tables`]) : `mdhd` contre la somme des durées des
//! échantillons ; `tkhd` contre la somme des durées de la liste d'édition (timescale du film)
//! s'il y en a une, sinon contre la somme des échantillons ; `mvhd` contre le plus grand `tkhd`
//! mesuré, avec l'image de la piste qui le donne. fMP4 local, à la fin d'une indexation
//! complète seulement : `mehd` contre la plus longue piste (tables du `moov` et fragments) ;
//! `mvhd`, `tkhd`, `mdhd` d'un `moov` fragmenté ne sont pas jugés ; rien pour une variante, ni
//! après un nouvel init, ni si un fragment a été coupé par une limite de l'analyseur. Écart
//! jugé exactement en entiers : strictement plus d'une image ([`diverges`]). Une durée de tous
//! les bits à 1 (inconnue) n'est pas jugée.
//!
//! Liste d'édition, pistes **vidéo** seulement (une liste audio de pré-roulement AAC, 2 112, ne
//! tombe sur aucune trame et c'est normal) : chaque entrée non vide doit avoir son `media_time`
//! sur l'instant de composition (`dts + cts_offset`) d'un échantillon ; mesuré : l'instant
//! d'échantillon le plus proche. Un message par piste (1re entrée fautive). fMP4 : instants
//! suivis au fil des fragments, jugé à la fin d'une indexation complète.
//!
//! Débits (MP4.DECL.05), pistes du 1er film d'une seule entrée : `btrt` puis `esds` de l'entrée
//! (`source`) contre les débits mesurés par [`ma_bmff::rates`] sur tous les échantillons (le code
//! qui écrit les débits des sources propres du corpus). Moyen : divergence si
//! `|déclaré − mesuré| × 100 > tolérance × mesuré` ; max (fenêtres glissantes d'une seconde,
//! ISO/IEC 14496-1 §7.2.6.6) : si `max mesuré × 100 > max déclaré × (100 + tolérance)` (un max
//! déclaré trop haut n'est pas une faute). Un champ nul n'est pas jugé (inconnu). Tolérance : celle
//! de l'ouverture ([`DeclaredOptions::bitrate_tolerance_pct`]). MP4 non fragmenté : aux tables ;
//! fMP4 : à la fin d'une indexation complète, comme les durées (rien après une annulation).
//!
//! Ruling 15 : `FFmpeg` 6.1 écrit `maxBitrate` = `avgBitrate`. Un max égal au moyen ne déclare
//! aucun pic (le max d'ISO/IEC 14496-1 est celui de toute fenêtre d'une seconde, égal au moyen
//! seulement pour un débit constant) : il n'est pas comparé, sans message ; le moyen l'est encore.
//! Un message `Info` aurait marqué chaque fichier de `FFmpeg`.
//!
//! Un `dts` qui recule (fMP4, `tfdt` remis en arrière) vide la fenêtre de
//! [`ma_bmff::rates::SlidingMax`] : le max mesuré est celui de chaque suite continue, une borne
//! basse du vrai max. Il ne peut donc que taire un max déclaré trop bas, jamais en inventer un ; le
//! moyen (somme des tailles et des durées) n'en dépend pas. La discontinuité elle-même est déjà
//! signalée par M8b (`mp4-tfdt-gap`) : elle n'a pas de message ici.
//!
//! Fréquence d'images (MP4.DECL.05) : celle que déclare le SPS de référence d'une entrée (VUI,
//! en-tête de séquence MPEG-2), seulement si `StreamDecl::frame_timing`, contre `timescale /
//! durée` d'une vidéo du 1er film dont les durées d'échantillons sont constantes (toutes égales
//! sauf la dernière) ; exacte en entiers (`timescale × den ≠ durée × num`). Position :
//! configuration (`avcC`, `hvcC`), sinon entrée. MP4 non fragmenté : durées connues aux tables ;
//! fMP4 : à la fin d'une indexation complète.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_bmff::rates::{SlidingMax, avg_bitrate};
use ma_bmff::{
    BoxPath, BoxTree, CodecConfig, Colr, Finding, FlagSource, FourCc, Fragment, Movie, SampleEntry,
    SampleTables, SubFamily, Track, Traf, VisualInfo,
};
use ma_core::{Codec, MsgDef, Param, ParamKind, PictureType, Severity};
use ma_es::{RapClass, StreamDecl, param_diff, param_set_ids, sequence_units, stream_decl};

use super::index::BmffSample;
use crate::messages::{
    MP4_DECL_BITRATE, MP4_DECL_COLR, MP4_DECL_CONFIG_FIELD, MP4_DECL_DIMS, MP4_DECL_DURATION,
    MP4_DECL_ELST_NOT_ON_SAMPLE, MP4_DECL_FRAME_RATE, MP4_DECL_LIMIT, MP4_DECL_PARAM_SET,
    MP4_DECL_PASP, MP4_DECL_RAP_NOT_SYNC, MP4_DECL_SYNC_NOT_RAP,
};

/// Réglages des contrôles déclaré/mesuré.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredOptions {
    /// Contrôles faits (vrai par défaut ; faux : mesure du surcoût seulement).
    pub enabled: bool,
    /// Écart toléré entre débit déclaré et mesuré, en % (de 1 à 100 ; 10 par défaut).
    pub bitrate_tolerance_pct: u8,
}

impl Default for DeclaredOptions {
    fn default() -> DeclaredOptions {
        DeclaredOptions {
            enabled: true,
            bitrate_tolerance_pct: 10,
        }
    }
}

/// Jeu de paramètres lu dans le flux (ou inséré depuis l'entrée, `inserted`) : sorte,
/// identifiant, octets (en-tête compris, octets d'émulation compris ; MPEG-2 : bloc de séquence,
/// codes de début internes compris).
pub(crate) struct ParamSeen<'a> {
    pub kind: ParamKind,
    pub id: u8,
    pub bytes: &'a [u8],
    pub inserted: bool,
}

/// Échantillon vidéo dont la tête porte un jeu de paramètres : piste, entrée de la piste
/// indexée, période, numéro (à partir de 1), image (rang de décodage).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ParamAt {
    pub track: u32,
    pub entry: u32,
    pub period: u32,
    pub sample: u32,
    pub decode_idx: u32,
}

/// Ce que la passe garde d'un échantillon vidéo résolu, vidé vers le contrôleur par
/// `Pass::drain` (une fois l'image publiée).
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeclSeen {
    pub sample: BmffSample,
    /// Point d'accès mesuré ; `None` : non jugé (tête non lue, AU non trouvée, piste chiffrée).
    pub rap: Option<RapClass>,
    pub picture: PictureType,
    pub decode_idx: u32,
    /// Type de NAL de la 1re tranche de l'AU (0 sans AU).
    pub nal_type: u8,
    /// L'échantillon vient d'un fragment (sinon des tables du `moov`).
    pub in_fragment: bool,
    /// [`ma_es::AuMeta::pic_struct`].
    pub pic_struct: Option<u8>,
}

/// Boîte qui déclare un drapeau : sorte, offset, chemin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FlagBox {
    source: FlagSource,
    offset: u64,
    path: BoxPath,
}

/// Plage d'échantillons d'un `traf` dont le drapeau vient de la même boîte : 1er rang dans le
/// `traf`, sorte, offset, rang du `trun` (sorties `trun`). Le chemin n'est construit qu'à la
/// création d'un constat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    first: u32,
    source: FlagSource,
    offset: u64,
    trun: u32,
}

/// `traf` d'une vidéo indexée en attente de ses échantillons : numéro du fragment (à partir de
/// 1), segment de variante, rangs du `moof` et du `traf` (chemin `moof[m]/traf[t]`), nombre
/// d'échantillons, plages.
struct TrafDecl {
    fragment: u32,
    segment: Option<u32>,
    ranks: Option<(u32, u32)>,
    samples: u32,
    runs: Vec<Run>,
}

/// Plages gardées au plus, toutes pistes confondues. Seules les vidéos indexées en gardent, et
/// seulement pour leurs échantillons pas encore jugés (fenêtre de lecture anticipée et images
/// pas encore publiées, quelques milliers par piste) : la borne ne se touche que sur un fichier
/// forgé (un `trun` par échantillon sur des millions d'échantillons en attente). Au-delà, la
/// piste qui déborde n'a plus ses drapeaux de fragments contrôlés, ce que dit `mp4-decl-limit`
/// (avertissement, une fois par piste) ; ses points d'accès déjà jugés restent rapportés.
pub(crate) const MAX_RUNS: usize = 1 << 18;

/// `trex` dont le chemin est gardé au plus (tous inits confondus).
const MAX_TREX_PATHS: usize = 4096;

/// Suite des `traf` d'une vidéo et position dans le 1er.
#[derive(Default)]
struct TrafQueue {
    trafs: VecDeque<TrafDecl>,
    at: u32,
    /// Plages des `traf` de la file.
    runs: usize,
}

/// Boîte d'un échantillon de fragment retrouvée dans la file : plage, segment, rangs.
#[derive(Clone, Copy)]
struct Hit {
    run: Run,
    segment: Option<u32>,
    ranks: Option<(u32, u32)>,
}

impl TrafQueue {
    /// Boîte qui déclare le drapeau du prochain échantillon du fragment `fragment` (les `traf`
    /// des fragments précédents, sautés par la passe, sont lâchés : leurs plages sont ôtées de
    /// `queued`).
    fn next(&mut self, fragment: u32, queued: &mut usize) -> Option<Hit> {
        while let Some(t) = self.trafs.front() {
            if t.fragment < fragment || self.at >= t.samples {
                *queued = queued.saturating_sub(t.runs.len());
                self.runs = self.runs.saturating_sub(t.runs.len());
                self.trafs.pop_front();
                self.at = 0;
            } else {
                break;
            }
        }
        let t = self.trafs.front()?;
        if t.fragment != fragment {
            return None;
        }
        let i = self.at;
        self.at += 1;
        let k = t.runs.partition_point(|r| r.first <= i).checked_sub(1)?;
        Some(Hit {
            run: t.runs[k],
            segment: t.segment,
            ranks: t.ranks,
        })
    }
}

/// Boîte qui déclare un champ : offset, chemin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct At {
    offset: u64,
    path: BoxPath,
}

/// En-tête d'une configuration (`avcC`, `hvcC`).
#[derive(Debug, Clone, Copy)]
enum Header {
    Avc {
        profile: u8,
        compat: u8,
        level: u8,
    },
    Hevc {
        profile_space: u8,
        tier: bool,
        profile: u8,
        compat: u32,
        level: u8,
    },
}

/// Champ qui diffère entre un jeu de la configuration et un jeu du flux : nom, valeurs.
type Diff = (&'static str, Param, Param);

/// Jeu d'une configuration : genre et identifiant lus, octets.
type ConfigSet = (Option<(ParamKind, u8)>, Vec<u8>);

/// Empreinte (FNV-1a, taille) d'un jeu du flux jugé, et champs qui diffèrent.
type Judged = ((u64, usize), Arc<[Diff]>);

/// Constats de valeurs gardés au plus, toutes pistes : une configuration fautive à chaque init
/// d'un fichier forgé (des centaines de milliers d'inits) ne les fait pas grandir sans fin.
/// Au-delà, les constats déjà gardés sont encore comptés, aucun n'est ajouté, et
/// `mp4-decl-limit` (`kind` « findings ») le dit, une fois par piste.
pub(crate) const MAX_VALS: usize = 4096;

/// Constats de jeux du flux en attente de la publication de leur image, gardés au plus, toutes
/// pistes : la fenêtre de la passe n'en tient d'ordinaire que quelques-uns par échantillon, mais
/// un flux forgé peut porter des milliers de jeux différents dans chaque tête. Au-delà, les
/// suivants sont lâchés et `mp4-decl-limit` (`kind` « findings ») le dit, une fois par piste.
pub(crate) const MAX_STAGED: usize = 1 << 16;

/// Champ d'un constat de valeur : champ d'une entrée, ou champ d'un jeu (code du genre,
/// identifiant, champ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ValKey {
    Field(&'static str),
    Set(u8, u8, &'static str),
}

/// Constats d'un échantillon en attente de la publication de son image (décision C3 : un index
/// arrêté ne rend que ce qui a été indexé).
enum Staged {
    /// Contrôles d'en-tête et d'image contre un SPS de référence lu dans le flux.
    Vals {
        init: u32,
        track: u32,
        segment: Option<u32>,
        vals: Vec<Val>,
    },
    /// Jeu du flux différent de celui de la configuration, vu `count` fois de suite dans la tête
    /// du même échantillon (les répétitions identiques sont comptées, pas gardées).
    Set {
        at: ParamAt,
        count: u64,
        segment: Option<u32>,
        kind: ParamKind,
        id: u8,
        diffs: Arc<[Diff]>,
        config: Arc<At>,
    },
}

/// Déclarations d'une entrée d'échantillon vidéo lisible (H.264, HEVC, MPEG-2, non chiffrée).
struct EntryDecl {
    codec: Codec,
    track: u32,
    /// Rang de l'init qui la déclare (clé de ses constats) et segment de cet init.
    init: u32,
    segment: Option<u32>,
    entry: At,
    /// Boîte de configuration (`avcC`, `hvcC`) et son en-tête.
    config: Option<(Arc<At>, Header)>,
    /// Jeux de la configuration (VPS, SPS, PPS) : genre et identifiant lus, octets.
    sets: Vec<ConfigSet>,
    visual: Option<VisualInfo>,
    pasp: Option<At>,
    colr: Option<At>,
    /// Taille du `tkhd` (pixels) et sa boîte.
    tkhd: Option<(u32, u32, At)>,
    /// SPS de référence connu : contrôles d'en-tête et d'image faits.
    referenced: bool,
    /// Fréquence d'images du SPS de référence (`num`, `den`), s'il la déclare et qu'elle se
    /// compare à une durée d'échantillon (`StreamDecl::frame_timing`).
    rate: Option<(u32, u32)>,
    /// Fréquence comparée aux durées d'échantillons (une fois par entrée).
    rate_judged: bool,
    /// HEVC : SPS de référence (et son VPS) dont la fréquence dépend du `pic_struct` d'une image, pas
    /// encore vu.
    unshown: Option<Vec<Vec<u8>>>,
    /// HEVC sans SPS dans la configuration : dernier VPS du flux (SPS de référence).
    vps: Option<Vec<u8>>,
    /// Empreinte (FNV-1a, taille) des derniers octets du flux jugés par (genre, identifiant), et
    /// champs qui diffèrent : un SPS du flux répété n'est relu qu'une fois.
    judged: HashMap<(ParamKind, u8), Judged>,
}

/// Constat d'une valeur déclarée (configuration, image) : constat, image, compte (`Some` pour
/// `mp4-decl-param-set`, paramètre `count` ajouté par [`DeclaredChecker::finish`]).
struct ValAgg {
    finding: Finding,
    frame: Option<u32>,
    count: Option<u64>,
}

/// Constat d'une valeur à ranger : message, boîte, champ, valeurs.
struct Val {
    def: &'static MsgDef,
    at: At,
    field: &'static str,
    declared: Param,
    measured: Param,
}

/// FNV-1a 64 bits.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Boîte de `tree` à l'offset `offset`.
fn at_offset(tree: &BoxTree, offset: u64) -> Option<At> {
    tree.node_starting_at(offset).map(|n| At {
        offset,
        path: tree.path_of(n),
    })
}

/// Nom normatif d'un genre de jeu.
fn kind_name(k: ParamKind) -> &'static str {
    match k {
        ParamKind::Vps => "VPS",
        ParamKind::Sps => "SPS",
        ParamKind::Pps => "PPS",
        ParamKind::Mpeg2Sequence => "sequence_header",
        ParamKind::Mpeg2Gop => "group_of_pictures_header",
    }
}

/// Rapport « num:den ».
fn ratio_text(n: u32, d: u32) -> Param {
    Param::Text(format!("{n}:{d}"))
}

/// Valeur absente d'un champ.
fn none() -> Param {
    Param::Text("-".to_owned())
}

/// Octets d'un jeu en hexadécimal (au plus 32, « … » au-delà).
fn hex(bytes: &[u8]) -> Param {
    use std::fmt::Write as _;
    let mut s = String::new();
    for b in bytes.iter().take(32) {
        let _ = write!(s, "{b:02x}");
    }
    if bytes.len() > 32 {
        s.push('…');
    }
    Param::Text(s)
}

/// `chroma_format_idc` d'une [`ma_core::Chroma`].
fn chroma_idc(c: ma_core::Chroma) -> u64 {
    match c {
        ma_core::Chroma::Monochrome => 0,
        ma_core::Chroma::C420 => 1,
        ma_core::Chroma::C422 => 2,
        ma_core::Chroma::C444 => 3,
    }
}

/// Valeur du champ `field` ([`ma_es::DECL_FIELDS`]) d'un jeu.
fn field_value(d: &StreamDecl, field: &str) -> Param {
    let u = |v: u64| Param::UInt(v);
    let colour = d.colour;
    match field {
        "profile_idc" => u(u64::from(d.profile)),
        "constraint_flags" => u(u64::from(d.compat)),
        "level_idc" => u(u64::from(d.level)),
        "width" => u(u64::from(d.seq.width)),
        "height" => u(u64::from(d.seq.height)),
        "chroma_format_idc" => u(chroma_idc(d.seq.chroma)),
        "bit_depth_luma" => u(u64::from(d.seq.bit_depth_luma)),
        "bit_depth_chroma" => u(u64::from(d.seq.bit_depth_chroma)),
        "sar" => d.seq.sar.map_or_else(none, |r| ratio_text(r.num, r.den)),
        "frame_rate" => d
            .picture_rate
            .map_or_else(none, |r| Param::Text(format!("{}/{}", r.num, r.den))),
        "colour_primaries" => colour.map_or_else(none, |c| u(u64::from(c.primaries))),
        "transfer_characteristics" => colour.map_or_else(none, |c| u(u64::from(c.transfer))),
        "matrix_coefficients" => colour.map_or_else(none, |c| u(u64::from(c.matrix))),
        "full_range" => d.full_range.map_or_else(none, |f| u(u64::from(f))),
        _ => none(),
    }
}

/// Champs qui diffèrent entre le jeu de la configuration `declared` et celui du flux
/// `measured`, avec leurs valeurs (`bytes` : octets en hexadécimal).
fn diffs(codec: Codec, declared: &[u8], measured: &[u8]) -> Vec<Diff> {
    let decl = |b: &[u8]| stream_decl(codec, &[b], None);
    let (a, b) = (decl(declared), decl(measured));
    param_diff(codec, declared, measured)
        .into_iter()
        .map(|field| match (&a, &b) {
            (Some(a), Some(b)) if field != "bytes" => {
                (field, field_value(a, field), field_value(b, field))
            }
            _ => (field, hex(declared), hex(measured)),
        })
        .collect()
}

/// Constat de `field` dans `out` si `declared` et `measured` diffèrent.
fn push_val(
    out: &mut Vec<Val>,
    def: &'static MsgDef,
    at: &At,
    field: &'static str,
    declared: u64,
    measured: u64,
) {
    if declared != measured {
        out.push(Val {
            def,
            at: at.clone(),
            field,
            declared: Param::UInt(declared),
            measured: Param::UInt(measured),
        });
    }
}

impl EntryDecl {
    /// Déclarations de l'entrée `e` de la vidéo `t` (init de rang `init`, segment `segment`) ;
    /// `None` pour une entrée d'un autre codec ou chiffrée.
    fn of(
        tree: &BoxTree,
        t: &Track,
        e: &SampleEntry,
        tkhd: Option<&(u32, u32, At)>,
        (init, segment): (u32, Option<u32>),
    ) -> Option<EntryDecl> {
        if e.protection.is_some() {
            return None;
        }
        let config_at = || e.config_offset.and_then(|o| at_offset(tree, o));
        let (codec, config, sets) = match &e.config {
            CodecConfig::Avc(a) => {
                let units: Vec<Vec<u8>> = a
                    .sps
                    .iter()
                    .chain(&a.sps_ext)
                    .chain(&a.pps)
                    .cloned()
                    .collect();
                let header = Header::Avc {
                    profile: a.profile,
                    compat: a.compat,
                    level: a.level,
                };
                (
                    Codec::H264,
                    config_at().map(|c| (Arc::new(c), header)),
                    units,
                )
            }
            CodecConfig::Hevc(h) => {
                let mut units = Vec::new();
                for k in [32u8, 33, 34] {
                    for (_, us) in h.arrays.iter().filter(|(x, _)| *x == k) {
                        units.extend(us.iter().cloned());
                    }
                }
                let header = Header::Hevc {
                    profile_space: h.profile_space,
                    tier: h.tier,
                    profile: h.profile,
                    compat: h.compat,
                    level: h.level,
                };
                (
                    Codec::Hevc,
                    config_at().map(|c| (Arc::new(c), header)),
                    units,
                )
            }
            CodecConfig::Mpeg2Video => (Codec::Mpeg2, None, Vec::new()),
            _ => return None,
        };
        let refs: Vec<&[u8]> = sets.iter().map(Vec::as_slice).collect();
        let ids = param_set_ids(codec, &refs);
        Some(EntryDecl {
            codec,
            track: t.track_id,
            init,
            segment,
            entry: at_offset(tree, e.offset)?,
            config,
            sets: ids.into_iter().zip(sets).collect(),
            visual: e.visual,
            pasp: e.decl.pasp.and_then(|o| at_offset(tree, o)),
            colr: e.decl.colr.and_then(|o| at_offset(tree, o)),
            tkhd: tkhd.cloned(),
            referenced: false,
            rate: None,
            rate_judged: false,
            unshown: None,
            vps: None,
            judged: HashMap::new(),
        })
    }

    /// Déclarations du 1er SPS de la configuration (VPS compris) ; `None` sans SPS lisible.
    fn config_reference(&mut self) -> Option<StreamDecl> {
        if !self
            .sets
            .iter()
            .any(|(id, _)| matches!(id, Some((ParamKind::Sps, _))))
        {
            return None;
        }
        let units: Vec<&[u8]> = self.sets.iter().map(|(_, b)| b.as_slice()).collect();
        let decl = stream_decl(self.codec, &units, None)?;
        self.unshown = unshown(&decl, &units);
        Some(decl)
    }

    /// `pic_struct` d'une image de l'entrée : la fréquence du SPS de référence qui l'attendait.
    fn shown(&mut self, pic_struct: u8) {
        let Some(units) = self.unshown.take() else {
            return;
        };
        let refs: Vec<&[u8]> = units.iter().map(Vec::as_slice).collect();
        if let Some(sps) = stream_decl(self.codec, &refs, Some(pic_struct)) {
            self.rate = reference_rate(&sps);
        }
    }

    /// SPS de référence `sps` connu : sa fréquence d'images gardée (voir [`frame_rate_val`]),
    /// contrôles d'en-tête et d'image.
    fn reference(&mut self, sps: &StreamDecl) -> Vec<Val> {
        self.referenced = true;
        self.rate = reference_rate(sps);
        self.checks(sps)
    }

    /// Boîte où se range le constat de fréquence : configuration, sinon entrée (MPEG-2).
    fn rate_at(&self) -> At {
        self.config
            .as_ref()
            .map_or_else(|| self.entry.clone(), |(at, _)| (**at).clone())
    }

    /// Contrôles d'en-tête et d'image contre le SPS de référence `sps` (voir le module).
    fn checks(&self, sps: &StreamDecl) -> Vec<Val> {
        let mut out = Vec::new();
        self.header_checks(sps, &mut out);
        self.image_checks(sps, &mut out);
        self.colr_checks(sps, &mut out);
        out
    }

    /// En-tête de la configuration (`avcC`, `hvcC`) contre le SPS de référence.
    fn header_checks(&self, sps: &StreamDecl, out: &mut Vec<Val>) {
        let Some((at, header)) = &self.config else {
            return;
        };
        let fields: Vec<(&'static str, u64, Option<u64>)> = match *header {
            Header::Avc {
                profile,
                compat,
                level,
            } => vec![
                ("profile", u64::from(profile), Some(u64::from(sps.profile))),
                (
                    "compatibility",
                    u64::from(compat),
                    Some(u64::from(sps.compat)),
                ),
                ("level", u64::from(level), Some(u64::from(sps.level))),
            ],
            Header::Hevc {
                profile_space,
                tier,
                profile,
                compat,
                level,
            } => vec![
                (
                    "profile_space",
                    u64::from(profile_space),
                    sps.profile_space.map(u64::from),
                ),
                ("tier", u64::from(tier), sps.tier.map(u64::from)),
                ("profile", u64::from(profile), Some(u64::from(sps.profile))),
                (
                    "compatibility",
                    u64::from(compat),
                    Some(u64::from(sps.compat)),
                ),
                ("level", u64::from(level), Some(u64::from(sps.level))),
            ],
        };
        for (field, declared, measured) in fields {
            if let Some(measured) = measured {
                push_val(out, &MP4_DECL_CONFIG_FIELD, at, field, declared, measured);
            }
        }
    }

    /// Dimensions de l'entrée, taille d'affichage du `tkhd` (SAR du VUI, sinon de `pasp`, sinon
    /// 1:1 ; écart de plus d'un pixel), `pasp` contre la SAR du flux (produits croisés).
    fn image_checks(&self, sps: &StreamDecl, out: &mut Vec<Val>) {
        let (sw, sh) = (u64::from(sps.seq.width), u64::from(sps.seq.height));
        if sw == 0 || sh == 0 {
            return;
        }
        // MPEG-2 : pas de SAR (le flux déclare un DAR) ; ni `pasp` ni largeur d'affichage.
        let mpeg2 = self.codec == Codec::Mpeg2;
        let sar = sps.seq.sar.filter(|s| !mpeg2 && s.num > 0 && s.den > 0);
        let pasp = self
            .visual
            .and_then(|v| v.pasp)
            .filter(|&(h, v)| !mpeg2 && h > 0 && v > 0);
        if let Some(v) = self.visual {
            push_val(
                out,
                &MP4_DECL_DIMS,
                &self.entry,
                "width",
                u64::from(v.width),
                sw,
            );
            push_val(
                out,
                &MP4_DECL_DIMS,
                &self.entry,
                "height",
                u64::from(v.height),
                sh,
            );
        }
        if let Some((w, h, at)) = &self.tkhd
            && (*w, *h) != (0, 0)
        {
            // SAR du flux d'abord (MP4.DECL.03 : le `tkhd` contre le SPS et ses VUI) ; `pasp`
            // seulement si le flux n'en déclare pas, sinon 1:1.
            let (num, den) = sar
                .map(|s| (s.num, s.den))
                .or(pasp)
                .map_or((1u64, 1u64), |(n, d)| (u64::from(n), u64::from(d)));
            let dw = (sw * num + den / 2) / den;
            let (w, h) = (u64::from(*w), u64::from(*h));
            if !mpeg2 && w.abs_diff(dw) > 1 {
                push_val(out, &MP4_DECL_DIMS, at, "display_width", w, dw);
            }
            if h.abs_diff(sh) > 1 {
                push_val(out, &MP4_DECL_DIMS, at, "display_height", h, sh);
            }
        }
        if let (Some((h, v)), Some(s), Some(at)) = (pasp, sar, &self.pasp)
            && u64::from(h) * u64::from(s.den) != u64::from(v) * u64::from(s.num)
        {
            out.push(Val {
                def: &MP4_DECL_PASP,
                at: at.clone(),
                field: "hSpacing:vSpacing",
                declared: ratio_text(h, v),
                measured: ratio_text(s.num, s.den),
            });
        }
    }

    /// `colr` (`nclx`, `nclc`) contre la description de couleur et l'intervalle du VUI.
    fn colr_checks(&self, sps: &StreamDecl, out: &mut Vec<Val>) {
        let (Some(colr), Some(at)) = (self.visual.and_then(|v| v.colr), &self.colr) else {
            return;
        };
        let (primaries, transfer, matrix, full) = match colr {
            Colr::Nclx {
                primaries,
                transfer,
                matrix,
                full_range,
            } => (primaries, transfer, matrix, Some(full_range)),
            Colr::Nclc {
                primaries,
                transfer,
                matrix,
            } => (primaries, transfer, matrix, None),
            Colr::Icc => return,
        };
        if let Some(vc) = sps.colour {
            for (field, declared, measured) in [
                ("colour_primaries", primaries, vc.primaries),
                ("transfer_characteristics", transfer, vc.transfer),
                ("matrix_coefficients", matrix, vc.matrix),
            ] {
                push_val(
                    out,
                    &MP4_DECL_COLR,
                    at,
                    field,
                    u64::from(declared),
                    u64::from(measured),
                );
            }
        }
        if let (Some(declared), Some(measured)) = (full, sps.full_range) {
            push_val(
                out,
                &MP4_DECL_COLR,
                at,
                "full_range",
                u64::from(declared),
                u64::from(measured),
            );
        }
    }
}

/// Constat agrégé : 1re occurrence et compte.
struct Agg {
    def: &'static MsgDef,
    severity: Severity,
    track: u32,
    at: FlagBox,
    segment: Option<u32>,
    measured: &'static str,
    sample: u32,
    decode_idx: u32,
    nal_type: u8,
    count: u64,
}

/// Contrôleur déclaré/mesuré d'une passe d'indexation (voir le module).
pub(crate) struct DeclaredChecker {
    opts: DeclaredOptions,
    /// Un `moov` a été lu (sans lui, tout appel est ignoré).
    movie: bool,
    /// Vidéos de l'init en vigueur : boîte qui déclare les drapeaux de leurs tables (`stss`, ou
    /// `stbl` sans `stss`).
    stss: HashMap<u32, FlagBox>,
    /// `trex` lus (tous inits) : offset ⇒ chemin.
    trex: HashMap<u64, BoxPath>,
    /// `traf` des vidéos indexées en attente de leurs échantillons.
    trafs: HashMap<u32, TrafQueue>,
    /// Plages gardées dans `trafs` (au plus [`MAX_RUNS`]).
    queued: usize,
    /// Pistes dont la file a débordé : drapeaux de fragments plus contrôlés.
    overflowed: HashSet<u32>,
    /// `mp4-decl-limit` des pistes débordées (un par piste), rendus par [`Self::finish`].
    limits: Vec<Finding>,
    /// Plus grand nombre de plages gardées par piste (mesure de la borne, tests).
    #[cfg(test)]
    peak: HashMap<u32, usize>,
    /// Constats par (période, piste, message, `field`).
    aggs: BTreeMap<(u32, u32, &'static str, &'static str), Agg>,
    /// Inits lus (rang du dernier).
    inits: u32,
    /// Entrées vidéo du dernier init par piste (rang dans l'init), en attente de leur rang dans
    /// la piste indexée ([`Self::map_entries`]).
    pending: HashMap<u32, Vec<Option<EntryDecl>>>,
    /// Entrées par (piste, rang dans la piste indexée) : au plus `MAX_TRACK_ENTRIES` par piste.
    entries: HashMap<(u32, u32), EntryDecl>,
    /// Constats de valeurs déclarées par (init ou période, piste, message, champ) : au plus
    /// [`MAX_VALS`].
    vals: BTreeMap<(u32, u32, &'static str, ValKey), ValAgg>,
    /// Pistes dont un constat de valeur n'a pas été gardé ([`MAX_VALS`]).
    vals_limited: HashSet<u32>,
    /// Constats des jeux du flux par piste, en attente de la publication de leur image (rang de
    /// décodage) ; au plus ceux des échantillons en attente de la passe.
    staged: HashMap<u32, VecDeque<(u32, Staged)>>,
    /// Constats gardés dans `staged` (au plus [`MAX_STAGED`]).
    staged_len: usize,
    /// Durées et listes d'édition du 1er film (MP4.DECL.04) ; `None` avant lui.
    film: Option<FilmTimes>,
    /// Vidéos du 1er film aux durées d'échantillons constantes : (durée, timescale) ; connues
    /// aux tables (MP4 non fragmenté) ou à la fin d'une indexation complète (fMP4).
    cadence: HashMap<u32, (u32, u32)>,
}

/// Fille de type `kind` du nœud `n`.
fn child(tree: &BoxTree, n: u32, kind: [u8; 4]) -> Option<u32> {
    tree.nodes[n as usize]
        .children
        .iter()
        .copied()
        .find(|&c| tree.nodes[c as usize].header.kind == kind)
}

/// Nom normatif d'un type d'image.
fn picture_name(p: PictureType) -> &'static str {
    match p {
        PictureType::I => "I",
        PictureType::P => "P",
        PictureType::B => "B",
        PictureType::Unknown => "UNKNOWN",
    }
}

/// Nom normatif d'un point d'accès qui permet de démarrer le décodage sans reprise ; `None` pour
/// un point de reprise (`Recovery`, jamais jugé) et pour l'absence de point d'accès.
fn rap_name(r: RapClass) -> Option<&'static str> {
    match r {
        RapClass::Idr => Some("IDR"),
        RapClass::Cra => Some("CRA"),
        RapClass::Bla => Some("BLA"),
        RapClass::Intra { .. } => Some("I"),
        RapClass::None | RapClass::Recovery { .. } | RapClass::PocRecovery { .. } => None,
    }
}

/// `mp4-decl-limit` de la piste `track` : limite `limit` atteinte (`kind` : `flags`, plages de
/// drapeaux en attente ; `findings`, constats de valeurs gardés).
fn limit_finding(
    track: u32,
    offset: u64,
    path: BoxPath,
    segment: Option<u32>,
    limit: usize,
    kind: &str,
) -> Finding {
    let mut f = Finding::new(
        &MP4_DECL_LIMIT,
        Severity::Warning,
        SubFamily::Declared,
        offset,
        path,
    )
    .param("track", Param::UInt(u64::from(track)))
    .param("limit", Param::UInt(limit as u64))
    .param("kind", Param::Text(kind.to_owned()));
    f.track = Some(track);
    f.segment = segment;
    f
}

impl DeclaredChecker {
    /// Contrôleur vide, construit avec les autres champs de la passe (aucun `moov` n'y est encore
    /// lu) ; sans [`Self::set_movie`], tout appel est ignoré.
    pub(crate) fn new(opts: DeclaredOptions) -> DeclaredChecker {
        DeclaredChecker {
            opts,
            movie: false,
            stss: HashMap::new(),
            trex: HashMap::new(),
            trafs: HashMap::new(),
            queued: 0,
            overflowed: HashSet::new(),
            limits: Vec::new(),
            #[cfg(test)]
            peak: HashMap::new(),
            aggs: BTreeMap::new(),
            inits: 0,
            pending: HashMap::new(),
            entries: HashMap::new(),
            vals: BTreeMap::new(),
            vals_limited: HashSet::new(),
            staged: HashMap::new(),
            staged_len: 0,
            film: None,
            cadence: HashMap::new(),
        }
    }

    fn on(&self) -> bool {
        self.opts.enabled && self.movie
    }

    /// Chaque `moov` lu, le 1er compris (période `Some(0)`), puis chaque nouvel init (`None`,
    /// segment `segment`) :
    /// boîte qui déclare les drapeaux des tables de chaque vidéo (`stss`, ou `stbl` sans `stss`),
    /// chemins des `trex`. Pistes d'un nouvel init sous leur identifiant public (celui de la piste
    /// du film qui les prend, voir `media::associate`). Les points d'accès sont rangés sous la période de chaque échantillon
    /// (`BmffSample::period`).
    ///
    /// Déclarations des entrées vidéo : contrôles d'en-tête et d'image faits tout de suite pour
    /// celles dont la configuration a un SPS. Le 1er film (`period` `Some`) les range sous leur
    /// rang (celui de la piste indexée) ; un nouvel init les garde en attente du rang que la passe
    /// leur donne ([`Self::map_entries`]).
    pub(crate) fn set_movie(
        &mut self,
        tree: &BoxTree,
        movie: &Movie,
        period: Option<u32>,
        segment: Option<u32>,
    ) {
        if !self.opts.enabled {
            return;
        }
        self.movie = true;
        if let Some(f) = &mut self.film {
            // Nouvel init : la durée du 1er film ne décrit plus le fichier.
            f.skip = true;
        } else {
            let (mut film, limits) = FilmTimes::of(tree, movie);
            film.tolerance = self.opts.bitrate_tolerance_pct;
            self.film = Some(film);
            self.limits.extend(limits);
        }
        self.stss.clear();
        self.inits += 1;
        self.pending.clear();
        for t in movie.tracks.iter().filter(|t| &t.handler == b"vide") {
            if t.node as usize >= tree.nodes.len() {
                continue;
            }
            self.entry_decls(tree, t, period.is_some(), segment);
            let stbl = child(tree, t.node, *b"mdia")
                .and_then(|n| child(tree, n, *b"minf"))
                .and_then(|n| child(tree, n, *b"stbl"));
            let Some(stbl) = stbl else {
                continue;
            };
            let (source, node) = match child(tree, stbl, *b"stss") {
                Some(n) => (FlagSource::Stss, n),
                None => (FlagSource::NoStss, stbl),
            };
            self.stss.insert(
                t.track_id,
                FlagBox {
                    source,
                    offset: tree.nodes[node as usize].header.offset,
                    path: tree.path_of(node),
                },
            );
        }
        for x in movie.extends.iter().flat_map(|e| &e.trex) {
            if self.trex.len() >= MAX_TREX_PATHS {
                break;
            }
            if let Some(n) = tree.node_starting_at(x.offset) {
                self.trex.insert(x.offset, tree.path_of(n));
            }
        }
    }

    /// Déclarations des entrées de la vidéo `t` (voir [`Self::set_movie`]).
    fn entry_decls(&mut self, tree: &BoxTree, t: &Track, first: bool, segment: Option<u32>) {
        let tkhd = child(tree, t.node, *b"tkhd").map(|n| {
            (
                t.width,
                t.height,
                At {
                    offset: tree.nodes[n as usize].header.offset,
                    path: tree.path_of(n),
                },
            )
        });
        let mut list = Vec::with_capacity(t.entries.len());
        for e in &t.entries {
            let mut d = EntryDecl::of(tree, t, e, tkhd.as_ref(), (self.inits, segment));
            if let Some(d) = &mut d
                && let Some(r) = d.config_reference()
            {
                let mut vals = d.reference(&r);
                vals.extend(frame_rate_val(d, self.cadence_of(t.track_id, d.codec)));
                self.add_vals(d.init, d.track, d.segment, vals);
            }
            list.push(d);
        }
        if first {
            for (k, d) in (1u32..).zip(list) {
                if let Some(d) = d {
                    self.entries.insert((t.track_id, k), d);
                }
            }
        } else {
            self.pending.insert(t.track_id, list);
        }
    }

    /// Cadence des tables du 1er film pour une entrée de codec `codec` de la piste `track` ;
    /// `None` si la piste y est d'un autre codec (rien n'est comparé d'un codec à l'autre).
    fn cadence_of(&self, track: u32, codec: Codec) -> Option<(u32, u32)> {
        let first = self.entries.get(&(track, 1));
        self.cadence
            .get(&track)
            .filter(|_| first.is_none_or(|d| d.codec == codec))
            .copied()
    }

    /// Nouvel init lu par la passe : l'entrée `k + 1` de la vidéo `track` y est l'entrée
    /// `map[k]` de la piste indexée (0 : aucune). Ses déclarations remplacent celles de
    /// l'entrée de ce rang, SPS de référence compris.
    pub(crate) fn map_entries(&mut self, track: u32, map: &[u32]) {
        let Some(list) = self.pending.remove(&track) else {
            return;
        };
        for (d, &k) in list.into_iter().zip(map) {
            if let Some(d) = d
                && k > 0
            {
                self.entries.insert((track, k), d);
            }
        }
    }

    /// Constats de valeurs `vals` de l'entrée de la piste `track` (clé `scope` : rang de l'init
    /// ou période), au plus un par champ.
    fn add_vals(&mut self, scope: u32, track: u32, segment: Option<u32>, vals: Vec<Val>) {
        for v in vals {
            let key = (scope, track, v.def.id, ValKey::Field(v.field));
            if self.vals.contains_key(&key) {
                continue;
            }
            if !self.room(track, &v.at, segment) {
                continue;
            }
            self.vals.entry(key).or_insert_with(|| {
                let mut f = Finding::new(
                    v.def,
                    Severity::Warning,
                    SubFamily::Declared,
                    v.at.offset,
                    v.at.path,
                )
                .param("track", Param::UInt(u64::from(track)))
                .param("field", Param::Text(v.field.to_owned()))
                .param("declared", v.declared)
                .param("measured", v.measured);
                f.track = Some(track);
                f.segment = segment;
                ValAgg {
                    finding: f,
                    frame: None,
                    count: None,
                }
            });
        }
    }

    /// Place pour un nouveau constat de valeur de la piste `track` ; sinon ([`MAX_VALS`]),
    /// `mp4-decl-limit` une fois par piste, sur la boîte `at` du constat refusé.
    fn room(&mut self, track: u32, at: &At, segment: Option<u32>) -> bool {
        if self.vals.len() < MAX_VALS {
            return true;
        }
        self.findings_limit(track, at, segment, MAX_VALS);
        false
    }

    /// `mp4-decl-limit` (`kind` « findings ») de la piste `track`, une fois par piste, sur la
    /// boîte `at` du constat refusé ; `limit` est la borne atteinte ([`MAX_VALS`] constats gardés
    /// ou [`MAX_STAGED`] constats en attente).
    fn findings_limit(&mut self, track: u32, at: &At, segment: Option<u32>, limit: usize) {
        if self.vals_limited.insert(track) {
            self.limits.push(limit_finding(
                track,
                at.offset,
                at.path.clone(),
                segment,
                limit,
                "findings",
            ));
        }
    }

    /// Constat `s` d'une image publiée (ou d'une indexation complète) rangé.
    fn commit(&mut self, s: Staged) {
        match s {
            Staged::Vals {
                init,
                track,
                segment,
                vals,
            } => self.add_vals(init, track, segment, vals),
            Staged::Set {
                at,
                count,
                segment,
                kind,
                id,
                diffs,
                config,
            } => {
                for (field, declared, measured) in diffs.iter() {
                    let key = (
                        at.period,
                        at.track,
                        MP4_DECL_PARAM_SET.id,
                        ValKey::Set(kind.code(), id, field),
                    );
                    if let Some(a) = self.vals.get_mut(&key) {
                        if let Some(c) = &mut a.count {
                            *c += count;
                        }
                        continue;
                    }
                    if !self.room(at.track, &config, segment) {
                        continue;
                    }
                    let mut f = Finding::new(
                        &MP4_DECL_PARAM_SET,
                        Severity::Error,
                        SubFamily::Declared,
                        config.offset,
                        config.path.clone(),
                    )
                    .param("track", Param::UInt(u64::from(at.track)))
                    .param("field", Param::Text((*field).to_owned()))
                    .param("declared", declared.clone())
                    .param("measured", measured.clone())
                    .param("kind", Param::Text(kind_name(kind).to_owned()))
                    .param("id", Param::UInt(u64::from(id)));
                    f.track = Some(at.track);
                    f.sample = Some(u64::from(at.sample));
                    f.segment = segment;
                    self.vals.insert(
                        key,
                        ValAgg {
                            finding: f,
                            frame: Some(at.decode_idx),
                            count: Some(count),
                        },
                    );
                }
            }
        }
    }

    /// Images de la piste `track` publiées jusqu'au rang `published` exclu : leurs constats de
    /// jeux du flux sont rangés (appelé par `Pass::drain`).
    pub(crate) fn publish(&mut self, track: u32, published: u32) {
        let Some(q) = self.staged.get_mut(&track) else {
            return;
        };
        let mut ready = Vec::new();
        while q.front().is_some_and(|(d, _)| *d < published) {
            if let Some((_, s)) = q.pop_front() {
                ready.push(s);
            }
        }
        self.staged_len = self.staged_len.saturating_sub(ready.len());
        for s in ready {
            self.commit(s);
        }
    }

    /// Chemin de la boîte de `hit`.
    fn path_of(&self, hit: &Hit) -> BoxPath {
        let traf = |extra: Option<(FourCc, u32)>| {
            let mut p = Vec::new();
            if let Some((m, t)) = hit.ranks {
                p.push((*b"moof", m));
                p.push((*b"traf", t));
            }
            p.extend(extra);
            BoxPath(p)
        };
        match hit.run.source {
            FlagSource::TrunSample | FlagSource::TrunFirst => traf(Some((*b"trun", hit.run.trun))),
            FlagSource::Tfhd => traf(Some((*b"tfhd", 0))),
            FlagSource::Trex => self.trex.get(&hit.run.offset).cloned().unwrap_or_default(),
            FlagSource::Stss | FlagSource::NoStss => traf(None),
        }
    }

    /// `pic_struct` d'une image indexée de l'entrée `key`.
    fn shown(&mut self, key: (u32, u32), pic_struct: u8) {
        let Some(codec) = (self.entries.get(&key))
            .filter(|d| d.unshown.is_some())
            .map(|d| d.codec)
        else {
            return;
        };
        let cadence = self.cadence_of(key.0, codec);
        let Some(d) = self.entries.get_mut(&key) else {
            return;
        };
        d.shown(pic_struct);
        if let Some(v) = frame_rate_val(d, cadence) {
            let (init, track, segment) = (d.init, d.track, d.segment);
            self.add_vals(init, track, segment, vec![v]);
        }
    }

    /// Échantillon vidéo indexé de la piste `track` : point d'accès mesuré `s.rap` contre le
    /// drapeau synchrone déclaré (voir le module).
    pub(crate) fn video_sample(&mut self, track: u32, s: &DeclSeen) {
        if !self.on() {
            return;
        }
        if let Some(pic_struct) = s.pic_struct {
            self.shown((track, s.sample.entry()), pic_struct);
        }
        let hit = if s.in_fragment && !self.overflowed.contains(&track) {
            let q = self.trafs.entry(track).or_default();
            q.next(s.sample.chunk_or_fragment, &mut self.queued)
        } else {
            None
        };
        let Some(rap) = s.rap else {
            return;
        };
        let sync = s.sample.sync();
        let (def, severity, measured) = match (sync, rap) {
            (true, r) if !r.is_start() => (
                &MP4_DECL_SYNC_NOT_RAP,
                Severity::Error,
                picture_name(s.picture),
            ),
            (false, r) => match rap_name(r) {
                Some(name) => (&MP4_DECL_RAP_NOT_SYNC, Severity::Warning, name),
                None => return,
            },
            (true, _) => return,
        };
        let (source, offset, segment) = match (&hit, s.in_fragment) {
            (Some(h), _) => (h.run.source, h.run.offset, h.segment),
            (None, false) => match self.stss.get(&track) {
                Some(b) => (b.source, b.offset, None),
                None => return,
            },
            (None, true) => return,
        };
        let key = (s.sample.period, track, def.id, source.name());
        if let Some(a) = self.aggs.get_mut(&key) {
            a.count += 1;
            return;
        }
        let path = match &hit {
            Some(h) => self.path_of(h),
            None => self
                .stss
                .get(&track)
                .map(|b| b.path.clone())
                .unwrap_or_default(),
        };
        self.aggs.insert(
            key,
            Agg {
                def,
                severity,
                track,
                at: FlagBox {
                    source,
                    offset,
                    path,
                },
                segment,
                measured,
                sample: s.sample.sample,
                decode_idx: s.decode_idx,
                nal_type: s.nal_type,
                count: 1,
            },
        );
    }

    /// Jeu de paramètres `p` vu dans la tête de l'échantillon `at` : SPS de référence d'une
    /// entrée qui n'en a pas encore, jeu du flux comparé à celui de même genre et identifiant de
    /// la configuration de l'entrée (voir le module).
    pub(crate) fn param_set(&mut self, at: &ParamAt, p: &ParamSeen<'_>) {
        if !self.on() || p.inserted {
            return;
        }
        let key = (at.track, at.entry);
        let Some(codec) = self.entries.get(&key).map(|d| d.codec) else {
            return;
        };
        let cadence = self.cadence_of(at.track, codec);
        let Some(d) = self.entries.get_mut(&key) else {
            return;
        };
        let mut vals = Vec::new();
        if !d.referenced {
            match (d.codec, p.kind) {
                (Codec::Hevc, ParamKind::Vps) => d.vps = Some(p.bytes.to_vec()),
                (Codec::H264 | Codec::Hevc, ParamKind::Sps) => {
                    let mut units: Vec<&[u8]> = d.vps.iter().map(Vec::as_slice).collect();
                    units.push(p.bytes);
                    if let Some(r) = stream_decl(d.codec, &units, None) {
                        d.unshown = unshown(&r, &units);
                        d.vps = None;
                        vals = d.reference(&r);
                        vals.extend(frame_rate_val(d, cadence));
                    }
                }
                (Codec::Mpeg2, ParamKind::Mpeg2Sequence) => {
                    if let Some(r) = stream_decl(d.codec, &sequence_units(p.bytes), None) {
                        vals = d.reference(&r);
                        vals.extend(frame_rate_val(d, cadence));
                    }
                }
                _ => {}
            }
        }
        let (init, segment) = (d.init, d.segment);
        let mut staged = Vec::new();
        if !vals.is_empty() {
            staged.push(Staged::Vals {
                init,
                track: at.track,
                segment,
                vals,
            });
        }
        let found = d
            .sets
            .iter()
            .find(|(id, _)| *id == Some((p.kind, p.id)))
            .map(|(_, b)| b);
        if let Some(declared) = found
            && declared.as_slice() != p.bytes
            && let Some((config, _)) = &d.config
        {
            let print = (fnv1a(p.bytes), p.bytes.len());
            let key = (p.kind, p.id);
            let ds = match d.judged.get(&key) {
                Some((pr, ds)) if *pr == print => Arc::clone(ds),
                _ => {
                    let ds: Arc<[Diff]> = diffs(d.codec, declared, p.bytes).into();
                    d.judged.insert(key, (print, Arc::clone(&ds)));
                    ds
                }
            };
            staged.push(Staged::Set {
                at: *at,
                count: 1,
                segment,
                kind: p.kind,
                id: p.id,
                diffs: ds,
                config: Arc::clone(config),
            });
        }
        for s in staged {
            self.stage(at.decode_idx, at.track, s);
        }
    }

    /// Constat `s` de l'image `decode_idx` de la piste `track` mis en attente : une répétition du
    /// dernier jeu attendu pour la même image (même genre, identifiant et écarts) n'est que
    /// comptée ; au-delà de [`MAX_STAGED`], lâché (`mp4-decl-limit`).
    fn stage(&mut self, decode_idx: u32, track: u32, s: Staged) {
        let q = self.staged.entry(track).or_default();
        if let (
            Some((
                d,
                Staged::Set {
                    count,
                    kind,
                    id,
                    diffs,
                    ..
                },
            )),
            Staged::Set {
                kind: k2,
                id: i2,
                diffs: d2,
                ..
            },
        ) = (q.back_mut(), &s)
            && *d == decode_idx
            && kind == k2
            && id == i2
            && Arc::ptr_eq(diffs, d2)
        {
            *count += 1;
            return;
        }
        if self.staged_len >= MAX_STAGED {
            let (at, segment) = match &s {
                Staged::Set {
                    config, segment, ..
                } => ((**config).clone(), *segment),
                Staged::Vals { vals, segment, .. } => match vals.first() {
                    Some(v) => (v.at.clone(), *segment),
                    None => return,
                },
            };
            self.findings_limit(track, &at, segment, MAX_STAGED);
            return;
        }
        self.staged_len += 1;
        q.push_back((decode_idx, s));
    }

    /// Tables du 1er film lues : MP4 non fragmenté, contrôles des durées et des listes
    /// d'édition (Tâches 6 et 7) ; fMP4, échantillons des tables du `moov` comptés avec ceux
    /// des fragments.
    /// Parcours des échantillons annulable (`cancel`, lu toutes les [`WALK_CHECK`] échantillons) :
    /// annulé, aucun constat de durée ni de liste d'édition.
    pub(crate) fn tables(
        &mut self,
        pairs: &[(u32, &SampleTables)],
        cancel: &AtomicBool,
    ) -> Vec<(Finding, Option<u32>)> {
        if !self.on() {
            return Vec::new();
        }
        let Some(film) = &mut self.film else {
            return Vec::new();
        };
        if film.fragmented {
            let limits = film.moov_tables(pairs, cancel);
            self.limits.extend(limits);
            Vec::new()
        } else {
            let out = film
                .check_tables(pairs, cancel)
                .into_iter()
                .map(|f| (f, None))
                .collect();
            self.cadence = film.cadences();
            self.judge_frame_rates();
            out
        }
    }

    /// Fréquence d'images de chaque entrée dont le SPS de référence est connu, contre les
    /// durées constantes de sa piste ([`Self::cadence`]), une fois par entrée.
    fn judge_frame_rates(&mut self) {
        let mut keys: Vec<(u32, u32)> = self.entries.keys().copied().collect();
        keys.sort_unstable();
        for k in keys {
            let cadence = self.cadence.get(&k.0).copied();
            let Some(d) = self.entries.get_mut(&k) else {
                continue;
            };
            if let Some(v) = frame_rate_val(d, cadence) {
                let (init, track, segment) = (d.init, d.track, d.segment);
                self.add_vals(init, track, segment, vec![v]);
            }
        }
    }

    /// Fragment lu d'un fMP4 local (pas d'une variante) : durées et instants de composition de
    /// ses échantillons, avant leur versement aux pistes.
    pub(crate) fn fragment(&mut self, frag: &Fragment) {
        if !self.on() {
            return;
        }
        if let Some(film) = &mut self.film {
            let limits = film.fragment(frag);
            self.limits.extend(limits);
        }
    }

    /// Variante HLS : aucun contrôle d'agrégat du film (durées, liste d'édition).
    pub(crate) fn variant(&mut self) {
        if let Some(f) = &mut self.film {
            f.skip = true;
        }
    }

    /// `traf` `t` du fragment numéro `fragment` (à partir de 1, segment `segment`) versé à une
    /// vidéo indexée (ni détachée ni finie : `push_trafs`), avant la résolution de ses
    /// échantillons : boîte qui déclare le drapeau de chacun, par plages. Au-delà de
    /// [`MAX_RUNS`] plages gardées, la piste n'est plus contrôlée (voir [`MAX_RUNS`]).
    pub(crate) fn traf(&mut self, fragment: u32, segment: Option<u32>, t: &Traf) {
        if !self.on() || t.samples.is_empty() || self.overflowed.contains(&t.track_id) {
            return;
        }
        let mut runs: Vec<Run> = Vec::new();
        for (i, s) in (0u32..).zip(&t.samples) {
            let (source, offset) = t.flag_source(i);
            if runs
                .last()
                .is_some_and(|r| r.source == source && r.offset == offset)
            {
                continue;
            }
            runs.push(Run {
                first: i,
                source,
                offset,
                trun: s.chunk.saturating_sub(1),
            });
        }
        let ranks = match t.flag_decl.traf_path().0.as_slice() {
            [(_, m), (_, k)] => Some((*m, *k)),
            _ => None,
        };
        if self.queued + runs.len() > MAX_RUNS {
            self.overflowed.insert(t.track_id);
            self.drop_track(t.track_id);
            // Limite atteinte : un avertissement par piste, sur la boîte qui déclare les drapeaux
            // du 1er échantillon du `traf` de trop.
            let hit = Hit {
                run: runs[0],
                segment,
                ranks,
            };
            let f = limit_finding(
                t.track_id,
                hit.run.offset,
                self.path_of(&hit),
                segment,
                MAX_RUNS,
                "flags",
            );
            self.limits.push(f);
            return;
        }
        self.queued += runs.len();
        let q = self.trafs.entry(t.track_id).or_default();
        q.runs += runs.len();
        q.trafs.push_back(TrafDecl {
            fragment,
            segment,
            ranks,
            samples: u32::try_from(t.samples.len()).unwrap_or(u32::MAX),
            runs,
        });
        #[cfg(test)]
        {
            let p = self.peak.entry(t.track_id).or_default();
            *p = (*p).max(q.runs);
        }
    }

    /// Vidéo finie (ou détachée sans retour) : sa file est lâchée.
    pub(crate) fn drop_track(&mut self, track: u32) {
        if let Some(q) = self.trafs.remove(&track) {
            self.queued = self.queued.saturating_sub(q.runs);
        }
    }

    /// Plus grand nombre de plages gardées par piste (tests).
    #[cfg(test)]
    pub(crate) fn peaks(&self) -> HashMap<u32, usize> {
        self.peak.clone()
    }

    /// Fin de l'indexation : constats agrégés (un par période, piste, message, `field`) ;
    /// `complete` faux (indexation arrêtée ou annulée) : aucun contrôle d'agrégat d'un fMP4.
    /// Constats des jeux du flux : ceux des images publiées seulement (tous si `complete`).
    pub(crate) fn finish(&mut self, complete: bool) -> Vec<(Finding, Option<u32>)> {
        let staged = std::mem::take(&mut self.staged);
        self.staged_len = 0;
        if complete {
            let mut tracks: Vec<_> = staged.into_iter().collect();
            tracks.sort_by_key(|(t, _)| *t);
            for (_, q) in tracks {
                for (_, s) in q {
                    self.commit(s);
                }
            }
        }
        self.trafs.clear();
        self.queued = 0;
        let film = match self.film.take() {
            Some(f) if complete && self.on() => {
                if f.fragmented {
                    self.cadence = f.cadences();
                    self.judge_frame_rates();
                }
                f.finish()
            }
            _ => Vec::new(),
        };
        let limits: Vec<(Finding, Option<u32>)> = std::mem::take(&mut self.limits)
            .into_iter()
            .map(|f| (f, None))
            .collect();
        limits
            .into_iter()
            .chain(std::mem::take(&mut self.aggs).into_values().map(|a| {
                let mut f = Finding::new(
                    a.def,
                    a.severity,
                    SubFamily::Declared,
                    a.at.offset,
                    a.at.path,
                )
                .param("track", Param::UInt(u64::from(a.track)))
                .param("field", Param::Text(a.at.source.name().to_owned()))
                .param(
                    "declared",
                    Param::Text(if a.def.id == MP4_DECL_SYNC_NOT_RAP.id {
                        "sync".to_owned()
                    } else {
                        "non-sync".to_owned()
                    }),
                )
                .param("measured", Param::Text(a.measured.to_owned()))
                .param("sample", Param::UInt(u64::from(a.sample)))
                .param("count", Param::UInt(a.count));
                if a.def.id == MP4_DECL_SYNC_NOT_RAP.id {
                    f = f.param("nal_type", Param::UInt(u64::from(a.nal_type)));
                }
                f.track = Some(a.track);
                f.sample = Some(u64::from(a.sample));
                f.segment = a.segment;
                (f, Some(a.decode_idx))
            }))
            .chain(std::mem::take(&mut self.vals).into_values().map(|v| {
                let mut f = v.finding;
                if let Some(c) = v.count {
                    f = f.param("count", Param::UInt(c));
                }
                (f, v.frame)
            }))
            .chain(film.into_iter().map(|f| (f, None)))
            .collect()
    }
}

/// Entrées non vides d'une liste d'édition vidéo comparées aux échantillons, au plus, par
/// piste ; au-delà, `mp4-decl-limit` (`kind` « edits »).
pub(crate) const MAX_EDITS: usize = 64;

/// Durées d'échantillon distinctes comptées au plus par piste d'un fMP4 (image de la piste) ;
/// au-delà, la piste n'a plus d'image et `mp4-decl-limit` (`kind` « durations ») le dit.
pub(crate) const MAX_DURATIONS: usize = 4096;

/// Durée « inconnue » : tous les bits à 1 (version 0 ou 1 de la boîte).
fn unknown(d: u64) -> bool {
    d == u64::from(u32::MAX) || d == u64::MAX
}

/// Écart strictement supérieur à une image : `|d·t_m − m·t_d| · t_f > f · t_d · t_m` (`d`,
/// `t_d` déclaré ; `m`, `t_m` mesuré ; image `f` au timescale `t_f`), exact en entiers. Un
/// produit qui déborde de 128 bits est plus grand que le membre de droite (au plus 2⁹⁶).
fn diverges(d: u64, t_d: u32, m: u64, t_m: u32, f: u64, t_f: u32) -> bool {
    let (d, t_d, m, t_m, f, t_f) = (
        u128::from(d),
        u128::from(t_d),
        u128::from(m),
        u128::from(t_m),
        u128::from(f),
        u128::from(t_f),
    );
    let gap = (d * t_m).abs_diff(m * t_d);
    match gap.checked_mul(t_f) {
        Some(left) => left > f * t_d * t_m,
        None => true,
    }
}

/// `x` ticks d'un timescale `from` ramenés au timescale `to`, arrondis.
fn rescale(x: u64, from: u32, to: u32) -> u64 {
    let v = (u128::from(x) * u128::from(to) + u128::from(from) / 2) / u128::from(from);
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// Durée mesurée : ticks et timescale.
#[derive(Debug, Clone, Copy)]
struct Span {
    ticks: u64,
    timescale: u32,
}

impl Span {
    /// `self` plus long que `o` (produits croisés).
    fn longer(self, o: Span) -> bool {
        u128::from(self.ticks) * u128::from(o.timescale)
            > u128::from(o.ticks) * u128::from(self.timescale)
    }
}

/// `mp4-decl-duration` : durée `declared` (timescale `t_d`) de la boîte `at` (`field`) contre
/// `measured`, ramenée à `t_d` pour les ticks.
fn duration_finding(
    track: u32,
    field: &str,
    at: &At,
    (declared, t_d): (u64, u32),
    measured: Span,
) -> Finding {
    let mut f = Finding::new(
        &MP4_DECL_DURATION,
        Severity::Warning,
        SubFamily::Declared,
        at.offset,
        at.path.clone(),
    )
    .param("track", Param::UInt(u64::from(track)))
    .param("field", Param::Text(field.to_owned()))
    .param("declared", Param::UInt(rescale(declared, t_d, 1000)))
    .param(
        "measured",
        Param::UInt(rescale(measured.ticks, measured.timescale, 1000)),
    )
    .param("declared_ticks", Param::UInt(declared))
    .param(
        "measured_ticks",
        Param::UInt(rescale(measured.ticks, measured.timescale, t_d)),
    )
    .param("timescale", Param::UInt(u64::from(t_d)));
    f.track = Some(track);
    f
}

/// Entrée non vide d'une liste d'édition vidéo : rang, `media_time`, instant d'échantillon le
/// plus proche vu.
#[derive(Debug, Clone, Copy)]
struct Wanted {
    entry: u32,
    media_time: i64,
    nearest: Option<i64>,
}

impl Wanted {
    fn see(&mut self, ct: i64) {
        let closer = match self.nearest {
            None => true,
            Some(n) => {
                let (a, b) = (ct.abs_diff(self.media_time), n.abs_diff(self.media_time));
                a < b || (a == b && ct < n)
            }
        };
        if closer {
            self.nearest = Some(ct);
        }
    }

    fn found(&self) -> bool {
        self.nearest == Some(self.media_time)
    }
}

/// PGCD (`gcd(0, b) = b`).
fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Fréquence de `sps`, si elle se compare à une durée d'échantillon.
fn reference_rate(sps: &StreamDecl) -> Option<(u32, u32)> {
    let rate = sps.seq.frame_rate.filter(|_| sps.frame_timing)?;
    (rate.num > 0 && rate.den > 0).then_some((rate.num, rate.den))
}

/// Unités `units` de `sps`, à relire quand le `pic_struct` d'une image sera connu.
fn unshown(sps: &StreamDecl, units: &[&[u8]]) -> Option<Vec<Vec<u8>>> {
    sps.wants_pic_struct
        .then(|| units.iter().map(|u| u.to_vec()).collect())
}

/// Rapport « num/den » réduit.
fn rate_text(num: u64, den: u64) -> Param {
    let g = gcd(num, den).max(1);
    Param::Text(format!("{}/{}", num / g, den / g))
}

/// `mp4-decl-frame-rate` de l'entrée `d` si sa fréquence (SPS de référence) n'est pas encore
/// jugée et que sa piste a des durées constantes `cadence` (durée, timescale) : divergence si
/// `timescale × den ≠ durée × num` (exact, `u128`) ; `declared` : fréquence du flux, `measured` :
/// `timescale / durée`, réduites. Jugée une fois par entrée.
fn frame_rate_val(d: &mut EntryDecl, cadence: Option<(u32, u32)>) -> Option<Val> {
    if d.rate_judged {
        return None;
    }
    let (num, den) = d.rate?;
    let (delta, timescale) = cadence?;
    d.rate_judged = true;
    if u128::from(timescale) * u128::from(den) == u128::from(delta) * u128::from(num) {
        return None;
    }
    Some(Val {
        def: &MP4_DECL_FRAME_RATE,
        at: d.rate_at(),
        field: "frame_rate",
        declared: rate_text(u64::from(num), u64::from(den)),
        measured: rate_text(u64::from(timescale), u64::from(delta)),
    })
}

/// Durées d'échantillons d'une vidéo, dans l'ordre de décodage : constantes si toutes égales
/// sauf la dernière (fin de piste).
#[derive(Debug, Clone, Copy, Default)]
struct Cadence {
    delta: Option<u32>,
    /// Une durée différente vue : elle doit être la dernière.
    odd: bool,
    variable: bool,
}

impl Cadence {
    fn push(&mut self, d: u32) {
        match self.delta {
            _ if self.variable => {}
            None => self.delta = Some(d),
            Some(_) if self.odd => self.variable = true,
            Some(x) => self.odd = d != x,
        }
    }

    /// `n` échantillons de durée `d` (deux suffisent à décider).
    fn push_run(&mut self, n: u64, d: u32) {
        for _ in 0..n.min(2) {
            self.push(d);
        }
    }

    /// Durée constante ; `None` si variable, nulle ou sans échantillon.
    fn constant(&self) -> Option<u32> {
        self.delta.filter(|&d| !self.variable && d > 0)
    }
}

/// Débits déclarés d'une piste : source (`btrt`, `esds`), `maxBitrate`, `avgBitrate` (bit/s),
/// boîte.
#[derive(Debug, Clone)]
struct RateDecl {
    source: &'static str,
    max: u32,
    avg: u32,
    at: At,
}

/// Débits mesurés d'une piste ([`ma_bmff::rates`], le code des sources propres du corpus).
#[derive(Debug, Clone)]
struct RateMeter {
    window: SlidingMax,
    bytes: u128,
    ticks: u128,
}

impl RateMeter {
    fn push(&mut self, dts: u64, size: u32, duration: u32) {
        self.window.push(dts, size);
        self.bytes += u128::from(size);
        self.ticks += u128::from(duration);
    }
}

/// `mp4-decl-bitrate` de `decl` (`field`) : `declared` contre `measured`.
fn bitrate_finding(
    track: u32,
    decl: &RateDecl,
    field: &str,
    (declared, measured): (u32, u64),
    tolerance: u8,
) -> Finding {
    let mut f = Finding::new(
        &MP4_DECL_BITRATE,
        Severity::Warning,
        SubFamily::Declared,
        decl.at.offset,
        decl.at.path.clone(),
    )
    .param("track", Param::UInt(u64::from(track)))
    .param("field", Param::Text(field.to_owned()))
    .param("declared", Param::UInt(u64::from(declared)))
    .param("measured", Param::UInt(measured))
    .param("source", Param::Text(decl.source.to_owned()))
    .param("tolerance_pct", Param::UInt(u64::from(tolerance)));
    f.track = Some(track);
    f
}

/// Durées déclarées d'une piste du 1er film et ce qui en est mesuré.
struct TrackTimes {
    track: u32,
    timescale: u32,
    mdhd: u64,
    tkhd: u64,
    mdhd_at: Option<At>,
    tkhd_at: Option<At>,
    elst_at: Option<At>,
    /// Somme des durées de la liste d'édition (timescale du film) ; `None` sans liste.
    edit_sum: Option<u64>,
    /// Vidéo : entrées non vides de sa liste d'édition (au plus [`MAX_EDITS`]).
    wanted: Vec<Wanted>,
    /// fMP4 : somme des durées des échantillons vus (tables du `moov` et fragments).
    sum: u64,
    /// fMP4 : compte de chaque durée d'échantillon (au plus [`MAX_DURATIONS`] durées).
    counts: HashMap<u32, u64>,
    /// fMP4 : plus de [`MAX_DURATIONS`] durées distinctes ; plus d'image.
    too_many: bool,
    /// Débits déclarés de son entrée (piste d'une seule entrée).
    rates: Vec<RateDecl>,
    /// Débits mesurés ; `Some` s'il y a des débits déclarés.
    meter: Option<RateMeter>,
    /// Vidéo : durées d'échantillons.
    cadence: Option<Cadence>,
    /// Échantillons parcourus pour la liste d'édition (tests).
    #[cfg(test)]
    walked: u64,
    /// Annulation posée après ce nombre d'échantillons parcourus (tests).
    #[cfg(test)]
    cancel_at: Option<u64>,
}

impl TrackTimes {
    /// Échantillon vu (tables ou fragment) : débits et durées.
    fn see_sample(&mut self, s: &ma_bmff::Sample) {
        if let Some(m) = &mut self.meter {
            m.push(s.dts, s.size, s.duration);
        }
        if let Some(c) = &mut self.cadence {
            c.push(s.duration);
        }
    }

    /// `mp4-decl-bitrate` de chaque débit déclaré (voir le module) ; rien sans échantillon.
    fn rate_findings(&self, tolerance: u8) -> Vec<Finding> {
        let mut out = Vec::new();
        let Some(m) = &self.meter else {
            return out;
        };
        if m.ticks == 0 || self.timescale == 0 {
            return out;
        }
        let avg = avg_bitrate(m.bytes, m.ticks, self.timescale);
        let max = m.window.max_bps();
        let tol = u128::from(tolerance);
        for d in &self.rates {
            if d.avg > 0
                && u128::from(d.avg).abs_diff(u128::from(avg)) * 100 > tol * u128::from(avg)
            {
                out.push(bitrate_finding(
                    self.track,
                    d,
                    "avgBitrate",
                    (d.avg, avg),
                    tolerance,
                ));
            }
            // Ruling 15 : `maxBitrate` = `avgBitrate` (FFmpeg 6.1) ne déclare aucun pic.
            if d.max > 0
                && d.max != d.avg
                && u128::from(max) * 100 > u128::from(d.max) * (100 + tol)
            {
                out.push(bitrate_finding(
                    self.track,
                    d,
                    "maxBitrate",
                    (d.max, max),
                    tolerance,
                ));
            }
        }
        out
    }

    /// Échantillon d'instant de composition `ct` : entrées de la liste d'édition cherchées.
    fn see_ct(&mut self, ct: i64) {
        for w in &mut self.wanted {
            w.see(ct);
        }
    }

    /// `mp4-decl-elst-not-on-sample` de la 1re entrée qui ne tombe sur aucun échantillon.
    fn elst_finding(&self) -> Option<Finding> {
        let at = self.elst_at.as_ref()?;
        let w = self.wanted.iter().find(|w| !w.found())?;
        let nearest = w.nearest?;
        let mut f = Finding::new(
            &MP4_DECL_ELST_NOT_ON_SAMPLE,
            Severity::Warning,
            SubFamily::Declared,
            at.offset,
            at.path.clone(),
        )
        .param("track", Param::UInt(u64::from(self.track)))
        .param("field", Param::Text("media_time".to_owned()))
        .param("declared", Param::Int(w.media_time))
        .param("measured", Param::Int(nearest))
        .param("entry", Param::UInt(u64::from(w.entry)));
        f.track = Some(self.track);
        Some(f)
    }

    /// Image de la piste (fMP4) : durée la plus fréquente, la plus courte à compte égal.
    fn frame(&self) -> Option<u64> {
        if self.too_many {
            return None;
        }
        self.counts
            .iter()
            .max_by_key(|&(&d, &n)| (n, std::cmp::Reverse(d)))
            .map(|(&d, _)| u64::from(d))
    }

    fn count(&mut self, duration: u32, n: u64) -> Option<Finding> {
        if self.too_many {
            return None;
        }
        if let Some(c) = self.counts.get_mut(&duration) {
            *c += n;
            return None;
        }
        if self.counts.len() < MAX_DURATIONS {
            self.counts.insert(duration, n);
            return None;
        }
        self.too_many = true;
        self.counts = HashMap::new();
        self.durations_limit()
    }

    /// `mp4-decl-limit` (`durations`) de la piste, sur son `mdhd`.
    fn durations_limit(&self) -> Option<Finding> {
        let at = self.mdhd_at.as_ref()?;
        Some(limit_finding(
            self.track,
            at.offset,
            at.path.clone(),
            None,
            MAX_DURATIONS,
            "durations",
        ))
    }
}

/// Instant de composition d'un échantillon (`dts + cts_offset`, timescale de la piste).
fn composition(s: &ma_bmff::Sample) -> i64 {
    i64::try_from(s.dts)
        .unwrap_or(i64::MAX)
        .saturating_add(i64::from(s.cts_offset))
}

/// Image d'une piste tirée de ses tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Aucun échantillon.
    Empty,
    Frame(u64),
    /// Plus de [`MAX_DURATIONS`] durées distinctes : pas d'image.
    TooMany,
}

/// Durée la plus fréquente de suites (compte, durée), la plus courte à compte égal ; au plus
/// [`MAX_DURATIONS`] durées distinctes comptées.
fn mode(runs: impl Iterator<Item = (u64, u32)>) -> Mode {
    let mut counts: HashMap<u32, u64> = HashMap::new();
    for (n, d) in runs {
        if let Some(c) = counts.get_mut(&d) {
            *c += n;
        } else if counts.len() < MAX_DURATIONS {
            counts.insert(d, n);
        } else {
            return Mode::TooMany;
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(d, n)| (n, std::cmp::Reverse(d)))
        .map_or(Mode::Empty, |(d, _)| Mode::Frame(u64::from(d)))
}

/// Échantillons parcourus entre deux lectures de l'annulation.
const WALK_CHECK: usize = 4096;

/// Instants de composition des échantillons de `tables` vus par `t`, jusqu'à ce que toutes ses
/// entrées cherchées soient trouvées ; faux si annulé (`cancel` lu toutes les [`WALK_CHECK`]
/// échantillons).
fn walk(t: &mut TrackTimes, tables: &SampleTables, cancel: &AtomicBool) -> bool {
    for (k, s) in tables.iter().enumerate() {
        if t.wanted.iter().all(Wanted::found) {
            break;
        }
        if k % WALK_CHECK == 0 && cancel.load(Ordering::Relaxed) {
            return false;
        }
        t.see_ct(composition(&s));
        #[cfg(test)]
        {
            t.walked += 1;
            // Annulation demandée par un autre fil au milieu du parcours (tests).
            if Some(t.walked) == t.cancel_at {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    true
}

/// Débits mesurés de `t` sur tous les échantillons de `tables` ; faux si annulé (`cancel` lu
/// toutes les [`WALK_CHECK`] échantillons). Sans débit déclaré, rien n'est parcouru.
fn meter_walk(t: &mut TrackTimes, tables: &SampleTables, cancel: &AtomicBool) -> bool {
    let Some(m) = &mut t.meter else {
        return true;
    };
    for (k, s) in tables.iter().enumerate() {
        if k % WALK_CHECK == 0 && cancel.load(Ordering::Relaxed) {
            return false;
        }
        m.push(s.dts, s.size, s.duration);
    }
    true
}

/// Durées et listes d'édition du 1er film (voir le module).
struct FilmTimes {
    fragmented: bool,
    timescale: u32,
    mvhd: u64,
    mvhd_at: Option<At>,
    /// `mehd` (timescale du film) et sa boîte.
    mehd: Option<(u64, At)>,
    tracks: Vec<TrackTimes>,
    /// Variante HLS, nouvel init, fragment ou tables coupés par une limite de l'analyseur :
    /// aucun contrôle d'agrégat d'un fMP4.
    skip: bool,
    /// Un `track_ID` en double (piste écartée par la passe, `mp4-track-id-duplicate`) : seule la
    /// 1re piste de chaque identifiant est gardée, `mvhd` et `mehd` ne sont pas jugés.
    duplicate: bool,
    /// Tolérance des débits en vigueur à l'ouverture, en %.
    tolerance: u8,
}

/// Boîte au bout du chemin `kinds` sous le nœud `n`.
fn descend(tree: &BoxTree, n: u32, kinds: &[[u8; 4]]) -> Option<At> {
    let mut n = n;
    for &k in kinds {
        n = child(tree, n, k)?;
    }
    Some(At {
        offset: tree.nodes[n as usize].header.offset,
        path: tree.path_of(n),
    })
}

/// Débits déclarés de la piste `t` (`btrt` puis `esds` de son entrée) ; aucun si elle a plusieurs
/// entrées (les débits d'une entrée ne décrivent qu'une part des échantillons) ou si aucun champ
/// n'est jugeable (déclaré nul : inconnu).
fn rate_decls(tree: &BoxTree, t: &Track) -> Vec<RateDecl> {
    let [e] = t.entries.as_slice() else {
        return Vec::new();
    };
    let at = |o: Option<u64>| o.and_then(|o| at_offset(tree, o));
    let mut out = Vec::new();
    let found = [
        (
            "btrt",
            e.btrt.map(|b| (b.max_bitrate, b.avg_bitrate)),
            e.decl.btrt,
        ),
        ("esds", e.esds_rates, e.decl.esds),
    ];
    for (source, rates, offset) in found {
        if let (Some((max, avg)), Some(at)) = (rates, at(offset))
            && (max > 0 || avg > 0)
        {
            out.push(RateDecl {
                source,
                max,
                avg,
                at,
            });
        }
    }
    out
}

impl FilmTimes {
    /// Durées du film `movie` ; `mp4-decl-limit` (`edits`) des listes d'édition vidéo trop
    /// longues.
    fn of(tree: &BoxTree, movie: &Movie) -> (FilmTimes, Vec<Finding>) {
        let moov = movie.moov.filter(|&n| (n as usize) < tree.nodes.len());
        let mut limits = Vec::new();
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        let mut duplicate = false;
        for t in &movie.tracks {
            // Comme la passe (S5) : la 1re piste de chaque identifiant, ses tables parcourues une
            // seule fois.
            if !seen.insert(t.track_id) {
                duplicate = true;
                continue;
            }
            let node = Some(t.node).filter(|&n| (n as usize) < tree.nodes.len());
            let at = |kinds: &[[u8; 4]]| node.and_then(|n| descend(tree, n, kinds));
            let elst_at = at(&[*b"edts", *b"elst"]);
            let mut wanted = Vec::new();
            if &t.handler == b"vide" {
                let non_empty = (0u32..).zip(&t.edits).filter(|(_, e)| e.media_time >= 0);
                for (k, e) in non_empty {
                    if wanted.len() == MAX_EDITS {
                        if let Some(a) = &elst_at {
                            limits.push(limit_finding(
                                t.track_id,
                                a.offset,
                                a.path.clone(),
                                None,
                                MAX_EDITS,
                                "edits",
                            ));
                        }
                        break;
                    }
                    wanted.push(Wanted {
                        entry: k,
                        media_time: e.media_time,
                        nearest: None,
                    });
                }
            }
            let rates = rate_decls(tree, t);
            let meter = (!rates.is_empty()).then(|| RateMeter {
                window: SlidingMax::new(t.timescale),
                bytes: 0,
                ticks: 0,
            });
            tracks.push(TrackTimes {
                track: t.track_id,
                timescale: t.timescale,
                mdhd: t.media_duration,
                tkhd: t.tkhd_duration,
                mdhd_at: at(&[*b"mdia", *b"mdhd"]),
                tkhd_at: at(&[*b"tkhd"]),
                elst_at,
                edit_sum: (!t.edits.is_empty()).then(|| {
                    t.edits
                        .iter()
                        .fold(0u64, |a, e| a.saturating_add(e.duration))
                }),
                wanted,
                sum: 0,
                counts: HashMap::new(),
                too_many: false,
                rates,
                meter,
                cadence: (&t.handler == b"vide").then(Cadence::default),
                #[cfg(test)]
                walked: 0,
                #[cfg(test)]
                cancel_at: None,
            });
        }
        let film = FilmTimes {
            fragmented: movie.extends.is_some(),
            timescale: movie.timescale,
            mvhd: movie.duration,
            mvhd_at: moov.and_then(|n| descend(tree, n, &[*b"mvhd"])),
            mehd: movie
                .extends
                .as_ref()
                .and_then(|e| e.fragment_duration)
                .zip(moov.and_then(|n| descend(tree, n, &[*b"mvex", *b"mehd"]))),
            tracks,
            skip: duplicate,
            duplicate,
            tolerance: DeclaredOptions::default().bitrate_tolerance_pct,
        };
        (film, limits)
    }

    /// Vidéos aux durées d'échantillons constantes : piste ⇒ (durée, timescale) ; aucune si les
    /// agrégats ne sont pas jugés.
    fn cadences(&self) -> HashMap<u32, (u32, u32)> {
        if self.skip {
            return HashMap::new();
        }
        self.tracks
            .iter()
            .filter(|t| t.timescale > 0)
            .filter_map(|t| Some((t.track, (t.cadence?.constant()?, t.timescale))))
            .collect()
    }

    /// MP4 non fragmenté : `mdhd`, `tkhd`, `mvhd`, listes d'édition vidéo contre les tables.
    fn check_tables(
        &mut self,
        pairs: &[(u32, &SampleTables)],
        cancel: &AtomicBool,
    ) -> Vec<Finding> {
        let mut out = Vec::new();
        let t_m = self.timescale;
        // `mvhd` : jugé si toutes les pistes ont leurs tables entières (et une seule piste par
        // identifiant).
        let mut whole = t_m > 0 && !self.duplicate;
        // Plus long `tkhd` mesuré : durée, image et timescale de sa piste, piste.
        let mut longest: Option<(Span, u64, u32, u32)> = None;
        for t in &mut self.tracks {
            let tables = pairs.iter().find(|(id, _)| *id == t.track).map(|p| p.1);
            let Some(tables) = tables.filter(|x| x.truncated.is_none()) else {
                whole = false;
                continue;
            };
            if !meter_walk(t, tables, cancel) {
                self.skip = true;
                return Vec::new();
            }
            out.extend(t.rate_findings(self.tolerance));
            if let Some(c) = &mut t.cadence {
                for (n, d) in tables.duration_runs() {
                    c.push_run(n, d);
                }
            }
            let f = match mode(tables.duration_runs()) {
                Mode::Frame(f) if t.timescale > 0 => f,
                Mode::TooMany => {
                    whole = false;
                    out.extend(t.durations_limit());
                    continue;
                }
                _ => {
                    // Piste sans échantillon : une liste d'édition non vide ferait d'elle la
                    // plus longue sans image pour la juger.
                    if t.edit_sum.is_some_and(|s| s > 0) {
                        whole = false;
                    }
                    continue;
                }
            };
            let samples = Span {
                ticks: tables.end_dts(),
                timescale: t.timescale,
            };
            if let Some(at) = &t.mdhd_at
                && !unknown(t.mdhd)
                && diverges(
                    t.mdhd,
                    t.timescale,
                    samples.ticks,
                    t.timescale,
                    f,
                    t.timescale,
                )
            {
                out.push(duration_finding(
                    t.track,
                    "mdhd",
                    at,
                    (t.mdhd, t.timescale),
                    samples,
                ));
            }
            let tkhd = match t.edit_sum {
                Some(s) => Span {
                    ticks: s,
                    timescale: t_m,
                },
                None => samples,
            };
            if tkhd.timescale > 0 {
                if let Some(at) = &t.tkhd_at
                    && t_m > 0
                    && !unknown(t.tkhd)
                    && diverges(t.tkhd, t_m, tkhd.ticks, tkhd.timescale, f, t.timescale)
                {
                    out.push(duration_finding(t.track, "tkhd", at, (t.tkhd, t_m), tkhd));
                }
                if longest.is_none_or(|(l, ..)| tkhd.longer(l)) {
                    longest = Some((tkhd, f, t.timescale, t.track));
                }
            }
            if !walk(t, tables, cancel) {
                self.skip = true;
                return Vec::new();
            }
        }
        if whole
            && let (Some((m, f, t_f, track)), Some(at)) = (longest, &self.mvhd_at)
            && !unknown(self.mvhd)
            && diverges(self.mvhd, t_m, m.ticks, m.timescale, f, t_f)
        {
            out.push(duration_finding(track, "mvhd", at, (self.mvhd, t_m), m));
        }
        out.extend(self.tracks.iter().filter_map(TrackTimes::elst_finding));
        out
    }

    /// fMP4 : échantillons des tables du `moov` ; constats de limite.
    fn moov_tables(&mut self, pairs: &[(u32, &SampleTables)], cancel: &AtomicBool) -> Vec<Finding> {
        let mut out = Vec::new();
        for t in &mut self.tracks {
            let Some(tables) = pairs.iter().find(|(id, _)| *id == t.track).map(|p| p.1) else {
                continue;
            };
            if tables.truncated.is_some() {
                self.skip = true;
            }
            t.sum = t.sum.saturating_add(tables.end_dts());
            for (n, d) in tables.duration_runs() {
                out.extend(t.count(d, n));
                if let Some(c) = &mut t.cadence {
                    c.push_run(n, d);
                }
            }
            if !meter_walk(t, tables, cancel) || !walk(t, tables, cancel) {
                self.skip = true;
                break;
            }
        }
        out
    }

    /// fMP4 : échantillons d'un fragment ; constats de limite.
    fn fragment(&mut self, frag: &Fragment) -> Vec<Finding> {
        let mut out = Vec::new();
        if !self.fragmented || self.skip {
            return out;
        }
        // Fragment coupé par une limite de l'analyseur : sommes partielles.
        if !frag.findings.is_empty() {
            self.skip = true;
            return out;
        }
        for traf in &frag.trafs {
            let Some(t) = self.tracks.iter_mut().find(|t| t.track == traf.track_id) else {
                continue;
            };
            for s in &traf.samples {
                t.sum = t.sum.saturating_add(u64::from(s.duration));
                out.extend(t.count(s.duration, 1));
                t.see_sample(s);
                if !t.wanted.is_empty() {
                    t.see_ct(composition(s));
                }
            }
        }
        out
    }

    /// Fin d'une indexation complète : `mehd` et listes d'édition vidéo d'un fMP4 local.
    fn finish(self) -> Vec<Finding> {
        if !self.fragmented || self.skip {
            return Vec::new();
        }
        let mut out: Vec<Finding> = self
            .tracks
            .iter()
            .flat_map(|t| t.rate_findings(self.tolerance))
            .collect();
        if self.timescale == 0 {
            return out;
        }
        let longest = self
            .tracks
            .iter()
            .filter(|t| t.timescale > 0)
            .map(|t| {
                (
                    Span {
                        ticks: t.sum,
                        timescale: t.timescale,
                    },
                    t,
                )
            })
            .reduce(|a, b| if b.0.longer(a.0) { b } else { a });
        if let (Some((m, t)), Some((d, at))) = (longest, &self.mehd)
            && let Some(f) = t.frame()
            && !unknown(*d)
            && diverges(*d, self.timescale, m.ticks, m.timescale, f, t.timescale)
        {
            out.push(duration_finding(
                t.track,
                "mehd",
                at,
                (*d, self.timescale),
                m,
            ));
        }
        out.extend(self.tracks.iter().filter_map(TrackTimes::elst_finding));
        out
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use ma_bmff::{FlagDecl, Sample};
    use ma_core::Codec;
    use ma_store::{StoreOptions, Workspace};
    use ma_testkit::bmff::{
        DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
    };
    use ma_testkit::{annexb_units, corpus_file};

    use super::*;
    use crate::{FsResolver, Location, Registry};

    /// `traf` d'un échantillon synchrone de la piste `track`, sans boîte de drapeaux connue.
    fn one_sample_traf(track: u32) -> Traf {
        Traf {
            track_id: track,
            tfdt: None,
            entry: 1,
            samples: vec![Sample {
                offset: 0,
                size: 1,
                dts: 0,
                cts_offset: 0,
                duration: 1,
                sync: true,
                entry: 1,
                chunk: 1,
            }],
            flag_decl: FlagDecl::default(),
        }
    }

    /// Plages gardées au plus [`MAX_RUNS`], toutes pistes : la piste qui déborde n'est plus
    /// contrôlée et sa file est lâchée ; les autres continuent.
    #[test]
    fn queued_runs_total_is_capped() {
        let mut c = DeclaredChecker::new(DeclaredOptions::default());
        c.movie = true;
        c.traf(1, None, &one_sample_traf(2));
        for k in 0..u32::try_from(MAX_RUNS).unwrap() + 8 {
            c.traf(k + 2, None, &one_sample_traf(1));
            assert!(c.queued <= MAX_RUNS, "{} plages gardées", c.queued);
        }
        assert!(c.overflowed.contains(&1));
        assert!(!c.trafs.contains_key(&1));
        assert_eq!(c.queued, 1, "seule la plage de la piste 2 reste");
        // La piste débordée n'est plus jugée ; l'autre l'est toujours.
        let seen = |track_sample: u32, fragment: u32| DeclSeen {
            sample: BmffSample {
                offset: 0,
                size: 1,
                sample: track_sample,
                dts_raw: 0,
                cts_offset: 0,
                period: 0,
                chunk_or_fragment: fragment,
                flags: BmffSample::SYNC,
                display_fields: 0,
            },
            rap: Some(RapClass::None),
            picture: PictureType::P,
            decode_idx: track_sample - 1,
            nal_type: 1,
            in_fragment: true,
            pic_struct: None,
        };
        c.video_sample(1, &seen(1, 2));
        c.video_sample(2, &seen(1, 1));
        // Une piste débordée ne regarde plus ses `traf` (et ne redit pas sa limite).
        c.traf(u32::MAX, None, &one_sample_traf(1));
        assert_eq!(c.queued, 1);
        let out = c.finish(false);
        let limits: Vec<&Finding> = out
            .iter()
            .map(|(f, _)| f)
            .filter(|f| f.def.id == "mp4-decl-limit")
            .collect();
        assert_eq!(limits.len(), 1, "{out:#?}");
        let l = limits[0];
        assert_eq!(
            (l.severity, l.sub, l.track),
            (Severity::Warning, SubFamily::Declared, Some(1))
        );
        assert_eq!(
            l.params,
            vec![
                ("track", Param::UInt(1)),
                ("limit", Param::UInt(MAX_RUNS as u64)),
                ("kind", Param::Text("flags".to_owned()))
            ]
        );
        let judged: Vec<Option<u32>> = out
            .iter()
            .filter(|(f, _)| f.def.id == "mp4-decl-sync-not-rap")
            .map(|(f, _)| f.track)
            .collect();
        assert_eq!(judged, vec![Some(2)]);
    }

    /// Entrée H.264 forgée de la piste `track` : un SPS d'identifiant 0 dans sa configuration.
    fn forged_entry(track: u32) -> EntryDecl {
        let at = At {
            offset: 100,
            path: BoxPath(vec![(*b"avcC", 0)]),
        };
        EntryDecl {
            codec: Codec::H264,
            track,
            init: 1,
            segment: None,
            entry: at.clone(),
            config: Some((
                Arc::new(at),
                Header::Avc {
                    profile: 100,
                    compat: 0,
                    level: 30,
                },
            )),
            sets: vec![(Some((ParamKind::Sps, 0)), vec![0x67, 100, 0, 30, 0xac])],
            visual: None,
            pasp: None,
            colr: None,
            tkhd: None,
            referenced: true,
            rate: None,
            rate_judged: false,
            unshown: None,
            vps: None,
            judged: HashMap::new(),
        }
    }

    /// S3 (revue de sécurité de la Tâche 5) : un flux forgé qui porte des milliers de jeux
    /// différents dans la tête de chaque échantillon, jamais publiés, garde au plus
    /// [`MAX_STAGED`] constats en attente ; `mp4-decl-limit` (`findings`) une fois par piste.
    /// Une répétition identique du même jeu pour la même image n'est que comptée.
    #[test]
    fn staged_param_sets_are_bounded() {
        let mut c = DeclaredChecker::new(DeclaredOptions::default());
        c.movie = true;
        for track in [1, 2] {
            c.entries.insert((track, 1), forged_entry(track));
        }
        let at = |track: u32, decode_idx: u32| ParamAt {
            track,
            entry: 1,
            period: 0,
            sample: decode_idx + 1,
            decode_idx,
        };
        // Même jeu répété 1 000 fois dans la tête de l'image 0 : une seule entrée, comptée.
        let same = [0x67u8, 66, 0, 30, 0xac];
        for _ in 0..1000 {
            c.param_set(
                &at(1, 0),
                &ParamSeen {
                    kind: ParamKind::Sps,
                    id: 0,
                    bytes: &same,
                    inserted: false,
                },
            );
        }
        assert_eq!(c.staged_len, 1);
        c.publish(1, 1);
        assert_eq!(c.staged_len, 0);
        let counts: Vec<Option<u64>> = c.vals.values().map(|v| v.count).collect();
        assert_eq!(counts, vec![Some(1000)], "un constat, 1 000 occurrences");
        // Jeux tous différents, deux pistes, 4 par image, jamais publiés.
        let n = u32::try_from(MAX_STAGED).unwrap() + 4096;
        for k in 0..n {
            for track in [1, 2] {
                let mut bytes = vec![0x67u8, 100, 0, 30];
                bytes.extend(k.to_be_bytes());
                c.param_set(
                    &at(track, 1 + k / 4),
                    &ParamSeen {
                        kind: ParamKind::Sps,
                        id: 0,
                        bytes: &bytes,
                        inserted: false,
                    },
                );
                let kept: usize = c.staged.values().map(VecDeque::len).sum();
                assert_eq!(kept, c.staged_len);
                assert!(c.staged_len <= MAX_STAGED, "{} en attente", c.staged_len);
            }
        }
        assert_eq!(c.staged_len, MAX_STAGED);
        // Publication de la piste 1 : sa place revient.
        c.publish(1, u32::MAX);
        assert_eq!(c.staged_len, c.staged[&2].len());
        let out = c.finish(true);
        let limits: Vec<&Finding> = out
            .iter()
            .map(|(f, _)| f)
            .filter(|f| f.def.id == "mp4-decl-limit")
            .collect();
        let mut tracks: Vec<Option<u32>> = limits.iter().map(|f| f.track).collect();
        tracks.sort_unstable();
        assert_eq!(tracks, vec![Some(1), Some(2)], "{limits:#?}");
        for l in &limits {
            assert!(
                l.params
                    .contains(&("kind", Param::Text("findings".to_owned()))),
                "{l:#?}"
            );
            // La borne atteinte est celle de la file d'attente, pas celle des constats gardés.
            assert!(
                l.params
                    .contains(&("limit", Param::UInt(MAX_STAGED as u64))),
                "{l:#?}"
            );
        }
        assert_eq!(c.staged_len, 0);
    }

    /// Seuil des durées : strictement plus d'une image, exact quels que soient les timescales ;
    /// un produit qui déborde de 128 bits est une divergence.
    #[test]
    fn duration_threshold_exact() {
        // mdhd 12 800 : image de 512.
        assert!(!diverges(128_512, 12_800, 128_000, 12_800, 512, 12_800));
        assert!(diverges(128_513, 12_800, 128_000, 12_800, 512, 12_800));
        // tkhd au timescale du film (1 000) contre 10 s d'échantillons à 48 kHz, trame de 1 024.
        assert!(!diverges(10_021, 1000, 480_000, 48_000, 1024, 48_000));
        assert!(diverges(10_022, 1000, 480_000, 48_000, 1024, 48_000));
        assert!(diverges(u64::MAX, u32::MAX, 0, u32::MAX, 1, u32::MAX));
        assert!(!diverges(
            u64::MAX,
            u32::MAX,
            u64::MAX,
            u32::MAX,
            1,
            u32::MAX
        ));
        assert!(unknown(u64::from(u32::MAX)) && unknown(u64::MAX) && !unknown(0));
        assert_eq!(rescale(195_840, 48_000, 1000), 4080);
        assert_eq!(rescale(u64::MAX, 1, u32::MAX), u64::MAX);
    }

    /// fMP4 : plus de [`MAX_DURATIONS`] durées d'échantillon distinctes sur une piste : plus
    /// d'image (durées non jugées), mémoire rendue, `mp4-decl-limit` (`durations`) une fois.
    #[test]
    fn distinct_durations_capped() {
        let mut t = TrackTimes {
            track: 3,
            timescale: 1000,
            mdhd: 0,
            tkhd: 0,
            mdhd_at: Some(At {
                offset: 10,
                path: BoxPath(vec![(*b"mdhd", 0)]),
            }),
            tkhd_at: None,
            elst_at: None,
            edit_sum: None,
            wanted: Vec::new(),
            sum: 0,
            counts: HashMap::new(),
            too_many: false,
            rates: Vec::new(),
            meter: None,
            cadence: None,
            walked: 0,
            cancel_at: None,
        };
        let n = u32::try_from(MAX_DURATIONS).unwrap();
        for d in 1..=n {
            assert!(t.count(d, 1).is_none());
            assert!(t.count(7, 2).is_none());
        }
        assert_eq!(t.frame(), Some(7));
        let limits: Vec<Finding> = (n + 1..n + 100).filter_map(|d| t.count(d, 1)).collect();
        assert_eq!(limits.len(), 1);
        assert_eq!(
            limits[0].params,
            vec![
                ("track", Param::UInt(3)),
                ("limit", Param::UInt(MAX_DURATIONS as u64)),
                ("kind", Param::Text("durations".to_owned()))
            ]
        );
        assert_eq!(limits[0].severity, Severity::Warning);
        assert!(t.counts.is_empty());
        assert_eq!(t.frame(), None);
    }

    /// MP4 non fragmenté forgé : vidéos `ids` (même `track_ID` possible) de `n` échantillons
    /// d'un octet, d'une image de 512 au timescale 12 800, liste d'édition d'une entrée dont le
    /// `media_time` (1) ne tombe sur aucun échantillon ; `mvhd` faux (+ 1 s).
    fn forged_film(ids: &[u32], n: usize) -> (BoxTree, Movie, Vec<SampleTables>) {
        let samples: Vec<SampleSpec> = (0..n)
            .map(|k| SampleSpec {
                data: vec![0],
                duration: 512,
                cts: 0,
                sync: k == 0,
                entry: 1,
            })
            .collect();
        let tracks = ids
            .iter()
            .map(|&id| TrackSpec {
                track_id: id,
                handler: *b"vide",
                timescale: 12_800,
                language: *b"und",
                entries: vec![SampleEntrySpec::Raw {
                    fourcc: *b"vp09",
                    body: vec![0; 78],
                }],
                samples: samples.clone(),
                edits: vec![ma_testkit::bmff::EditSpec {
                    duration: (n as u64) * 40,
                    media_time: 1,
                    rate: 1,
                }],
                length_size: 0,
            })
            .collect();
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"isom", vec![*b"isom"])),
            movie_timescale: 1000,
            tracks,
            layout: Layout::MoovFirst,
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        });
        let bytes = ma_testkit::bmff_edit::apply(
            &bytes,
            &[ma_testkit::bmff_edit::BoxEdit::Set {
                at: ma_testkit::bmff_edit::BoxSel::parse("moov/mvhd").unwrap(),
                field: "duration".to_owned(),
                value: i64::try_from(n).unwrap() * 40 + 1000,
            }],
        )
        .unwrap();
        let limits = ma_bmff::Limits::default();
        let cancel = AtomicBool::new(false);
        let tree = ma_bmff::read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
        let movie = ma_bmff::parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
        let budget = ma_bmff::SampleBudget::new(&limits);
        let tables = movie
            .tracks
            .iter()
            .map(|t| ma_bmff::sample_tables(&bytes, &tree, t, &limits, &budget, &cancel).unwrap())
            .collect();
        (tree, movie, tables)
    }

    /// S4 : pistes forgées de même `track_ID` : seule la 1re est gardée, ses tables parcourues
    /// une fois ; `mvhd` (faux) n'est pas jugé, la passe ayant écarté la piste en double
    /// (`mp4-track-id-duplicate`).
    #[test]
    fn duplicate_track_ids_walked_once() {
        const N: usize = 50_000;
        let (tree, movie, tables) = forged_film(&[1, 1, 1], N);
        assert_eq!(movie.tracks.len(), 3);
        let (mut film, _) = FilmTimes::of(&tree, &movie);
        assert_eq!(film.tracks.len(), 1);
        assert!(film.duplicate);
        // Comme `read_movie` : une seule paire par identifiant.
        let pairs = [(1u32, &tables[0])];
        let out = film.check_tables(&pairs, &AtomicBool::new(false));
        assert_eq!(film.tracks[0].walked, N as u64, "un seul parcours");
        let ids: Vec<(&str, Option<String>)> = out
            .iter()
            .map(|f| {
                (
                    f.def.id,
                    f.params
                        .iter()
                        .find(|(k, _)| *k == "field")
                        .map(|(_, v)| format!("{v:?}")),
                )
            })
            .collect();
        assert_eq!(ids.len(), 1, "{ids:?}");
        assert_eq!(ids[0].0, "mp4-decl-elst-not-on-sample");
        // Sans doublon, `mvhd` est jugé (contrôle du montage).
        let (tree, movie, tables) = forged_film(&[1], 100);
        let (mut film, _) = FilmTimes::of(&tree, &movie);
        let out = film.check_tables(&[(1, &tables[0])], &AtomicBool::new(false));
        assert!(
            out.iter().any(|f| f.def.id == "mp4-decl-duration"),
            "{out:#?}"
        );
    }

    /// S4 : annulation pendant le parcours d'une grande table : le parcours s'arrête à la
    /// lecture suivante de `cancel` (au plus [`WALK_CHECK`] échantillons après), aucun constat.
    /// Sans délai : l'annulation est posée sur un état (nombre d'échantillons parcourus).
    #[test]
    fn cancel_during_check_tables() {
        const N: usize = 400_000;
        let (tree, movie, tables) = forged_film(&[1], N);
        // Sans annulation : parcours entier.
        let (mut film, _) = FilmTimes::of(&tree, &movie);
        let out = film.check_tables(&[(1, &tables[0])], &AtomicBool::new(false));
        assert_eq!(film.tracks[0].walked, N as u64);
        assert_eq!(out.len(), 2, "{out:#?}");
        // Annulation déjà demandée : rien de parcouru.
        let (mut film, _) = FilmTimes::of(&tree, &movie);
        let out = film.check_tables(&[(1, &tables[0])], &AtomicBool::new(true));
        assert_eq!(film.tracks[0].walked, 0);
        assert!(out.is_empty(), "{out:#?}");
        // Annulation posée au 10 000e échantillon (comme par la passe, d'un autre fil) : arrêt à
        // la lecture suivante de `cancel`, aucun constat.
        let cancel = AtomicBool::new(false);
        let (mut film, _) = FilmTimes::of(&tree, &movie);
        film.tracks[0].cancel_at = Some(10_000);
        let out = film.check_tables(&[(1, &tables[0])], &cancel);
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(film.tracks[0].walked, 3 * WALK_CHECK as u64);
        assert!(out.is_empty(), "{out:#?}");
        // fMP4 : même arrêt dans les tables du `moov`, plus aucun contrôle d'agrégat.
        let cancel = AtomicBool::new(false);
        let (mut film, _) = FilmTimes::of(&tree, &movie);
        film.tracks[0].cancel_at = Some(10_000);
        let _ = film.moov_tables(&[(1, &tables[0])], &cancel);
        assert_eq!(film.tracks[0].walked, 3 * WALK_CHECK as u64);
        assert!(film.skip);
    }

    /// S4 : `mode` ne compte pas plus de [`MAX_DURATIONS`] durées distinctes.
    #[test]
    fn mode_distinct_durations_capped() {
        let n = u32::try_from(MAX_DURATIONS).unwrap();
        assert_eq!(
            mode((1..=n).map(|d| (u64::from(d % 7 + 1), d))),
            Mode::Frame(6)
        );
        assert_eq!(mode((1..=n + 1).map(|d| (1, d))), Mode::TooMany);
        assert_eq!(mode(std::iter::empty()), Mode::Empty);
    }

    /// `es_h264` aux unités coupées à 200 octets.
    fn short_h264() -> Vec<u8> {
        let es = std::fs::read(corpus_file("es_h264")).unwrap();
        let mut short = Vec::new();
        for (_, u) in annexb_units(&es, true) {
            short.extend([0, 0, 0, 1]);
            short.extend(&u[..u.len().min(200)]);
        }
        short
    }

    /// fMP4 forgé : vidéo H.264 indexée (piste 1) et vidéo `vp09` non lue (piste 2, listée sans
    /// index), 2 000 fragments d'un échantillon chacune, drapeaux par échantillon dans les
    /// `trun`. Les `traf` de la piste 2 ne sont jamais gardés.
    #[test]
    fn unindexed_video_trafs_never_queued() {
        const N: usize = 2_000;
        let (config, base) = es_samples(&short_h264(), Codec::H264, 4, 3600);
        let video: Vec<SampleSpec> = base.iter().cycle().take(N).cloned().collect();
        let other: Vec<SampleSpec> = (0..N)
            .map(|k| SampleSpec {
                data: vec![0; 16],
                duration: 3600,
                cts: 0,
                sync: k % 2 == 0,
                entry: 1,
            })
            .collect();
        let track = |id: u32, entry: SampleEntrySpec, samples: Vec<SampleSpec>, ls: u8| TrackSpec {
            track_id: id,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![entry],
            samples,
            edits: Vec::new(),
            length_size: ls,
        };
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"iso6", vec![*b"iso6"])),
            movie_timescale: 1000,
            tracks: vec![
                track(
                    1,
                    SampleEntrySpec::Avc {
                        config,
                        width: 1280,
                        height: 720,
                    },
                    video,
                    4,
                ),
                track(
                    2,
                    SampleEntrySpec::Raw {
                        fourcc: *b"vp09",
                        body: vec![0; 78],
                    },
                    other,
                    0,
                ),
            ],
            layout: Layout::Fragmented {
                samples_per_fragment: 1,
                sidx: false,
                styp: None,
                tfdt: true,
                one_track_per_fragment: false,
                defaults_in: DefaultsIn::Trun,
            },
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forged.mp4");
        std::fs::write(&path, bytes).unwrap();
        let m = Registry::mvp()
            .open(
                Location::File(path),
                Arc::new(FsResolver),
                &Arc::new(Workspace::temporary().unwrap()),
                StoreOptions::default(),
            )
            .unwrap();
        let t0 = Instant::now();
        while m.index_end().is_none() {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "indexation sans fin"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        m.index_end().unwrap().unwrap();
        let index = m.bmff().unwrap().index();
        assert_eq!(index.declared_peak(2), 0, "piste non indexée gardée");
        let peak = index.declared_peak(1);
        assert!(peak > 0 && peak < N, "{peak} plages gardées pour la vidéo");
    }

    /// Fichier forgé de [`MAX_VALS`] + 50 inits : un `moov` dont l'entrée dit 1296 de large
    /// (le flux : 1280) devant chaque fragment d'un échantillon. Les constats de valeurs restent
    /// au plus [`MAX_VALS`] ; `mp4-decl-limit` (`findings`) le dit une fois.
    #[test]
    fn value_findings_capped_over_many_inits() {
        const N: usize = MAX_VALS + 50;
        let (config, base) = es_samples(&short_h264(), Codec::H264, 4, 3600);
        let samples: Vec<SampleSpec> = base
            .iter()
            .filter(|s| s.sync)
            .cycle()
            .take(N)
            .cloned()
            .collect();
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"iso6", vec![*b"iso6"])),
            movie_timescale: 1000,
            tracks: vec![TrackSpec {
                track_id: 1,
                handler: *b"vide",
                timescale: 90_000,
                language: *b"und",
                entries: vec![SampleEntrySpec::Avc {
                    config,
                    width: 1296,
                    height: 720,
                }],
                samples,
                edits: Vec::new(),
                length_size: 4,
            }],
            layout: Layout::Fragmented {
                samples_per_fragment: 1,
                sidx: false,
                styp: None,
                tfdt: true,
                one_track_per_fragment: false,
                defaults_in: DefaultsIn::Trun,
            },
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        });
        let tops = ma_testkit::bmff::top_level(&bytes);
        let moov = tops.iter().find(|b| &b.1 == b"moov").unwrap();
        let moov = &bytes[moov.0..moov.0 + moov.2];
        let mut forged = Vec::new();
        let mut moofs = 0;
        for &(at, kind, size) in &tops {
            if &kind == b"moof" {
                moofs += 1;
                if moofs > 1 {
                    forged.extend_from_slice(moov);
                }
            }
            forged.extend_from_slice(&bytes[at..at + size]);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("inits.mp4");
        std::fs::write(&path, forged).unwrap();
        let m = Registry::mvp()
            .open(
                Location::File(path),
                Arc::new(FsResolver),
                &Arc::new(Workspace::temporary().unwrap()),
                // Tout est enregistré (pas de mise en sourdine à 1 000 par message).
                StoreOptions {
                    mute_after: None,
                    ..StoreOptions::default()
                },
            )
            .unwrap();
        let t0 = Instant::now();
        while m.index_end().is_none() {
            assert!(
                t0.elapsed() < Duration::from_secs(120),
                "indexation sans fin"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        m.index_end().unwrap().unwrap();
        m.store().flush().unwrap();
        let d: Vec<_> = m
            .store()
            .messages(
                &ma_store::MessageFilter::default(),
                ma_store::PageFrom::Start,
                100_000,
            )
            .unwrap()
            .into_iter()
            .filter(|x| x.sub_family == "Declared")
            .collect();
        let limits: Vec<_> = d.iter().filter(|x| x.id == "mp4-decl-limit").collect();
        assert_eq!(limits.len(), 1, "{limits:#?}");
        assert!(
            limits[0]
                .params
                .iter()
                .any(|(k, v)| k == "kind" && *v == Param::Text("findings".to_owned())),
            "{limits:#?}"
        );
        let dims = d.iter().filter(|x| x.id == "mp4-decl-dims").count();
        assert_eq!(dims, MAX_VALS, "constats de valeurs gardés");
    }

    /// Durées constantes sauf la dernière : constantes ; une durée différente ailleurs, ou deux,
    /// rendent la suite variable ; décidé sur deux échantillons d'une suite.
    #[test]
    fn cadence_constant_but_last() {
        let of = |runs: &[(u64, u32)]| {
            let mut c = Cadence::default();
            for &(n, d) in runs {
                c.push_run(n, d);
            }
            c.constant()
        };
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[(100, 512)]), Some(512));
        assert_eq!(of(&[(99, 512), (1, 100)]), Some(512));
        assert_eq!(of(&[(99, 512), (2, 100)]), None);
        assert_eq!(of(&[(50, 512), (1, 100), (49, 512)]), None);
        assert_eq!(of(&[(1, 256), (1, 768), (1, 256)]), None);
        assert_eq!(of(&[(10, 0)]), None);
        let mut c = Cadence::default();
        for d in [512, 512, 512, 100] {
            c.push(d);
        }
        assert_eq!(c.constant(), Some(512));
        c.push(512);
        assert_eq!(c.constant(), None);
    }
}
