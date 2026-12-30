//! Découpage d'un flux élémentaire vidéo en unités d'accès (AU) et classification ; découpage
//! d'un flux élémentaire audio en trames ([`audio_framer`]).
//!
//! Le découpeur ([`framer`], [`framer_with`]) reçoit les octets d'un flux élémentaire (Annex B
//! pour H.264 et HEVC, codes de début MPEG-2) par morceaux de taille quelconque et rend les
//! frontières des AU, en offsets dans le flux poussé, avec leurs métadonnées : type d'image,
//! point d'accès aléatoire, image de tête, champ, paramètres présents. Il ne connaît pas le
//! conteneur.
//!
//! Chaque unité est lue **une fois**, en mode rapide, par la crate de sa norme (`ma-h264`,
//! `ma-h265`, `ma-mpeg2v`) : jeux de paramètres entiers, en-tête de chaque tranche (niveau
//! [`SyntaxLevel::Full`]). Le découpeur rend aussi des événements ([`AuFramer::events`]) : les
//! jeux de paramètres dont le contenu change et les fautes de syntaxe, sous la règle
//! anti-noyade D4 (voir [`EsEvent`]).
//!
//! La mémoire est bornée : le découpeur ne garde jamais l'AU entière, seulement l'état des codes
//! de début, les premiers octets de l'unité en cours ([`MAX_PARAM_SET_BYTES`] au plus pour un
//! jeu de paramètres, 1 024 pour une tranche, [`MAX_HEADER_BYTES`] pour le reste), les jeux de
//! paramètres en vigueur (tableaux fixes) et leurs empreintes, et les événements en attente
//! (4 096 au plus).
//!
//! [`au_syntax`] reconstruit à la demande les arbres syntaxiques d'une image : jeux de
//! paramètres en vigueur, relus comme à leur réception, et unités de l'image ([`SyntaxContext`],
//! [`units`]) ; [`au_data`] en tire les données de l'image et de sa séquence, [`PocWalker`] le
//! POC ; [`video_facts`] donne les faits typés d'une séquence, d'après sa 1re image.
//!
//! [`detect_es`] reconnaît un flux élémentaire vidéo brut par son contenu (STRUCT.OPEN.03) ;
//! [`rap_kind`] est la correspondance, partagée par les index TS et ES brut, entre la classe de
//! point d'accès lue dans l'AU et le [`ma_core::RapKind`] de l'index.
//!
//! Le découpeur audio ne lit que les en-têtes de trame (aucun décodage du son) et garde au plus
//! une trame et l'en-tête suivant ([`MAX_AUDIO_FRAME_BYTES`]).

mod audio;
mod buffers;
mod decl;
mod detect;
mod display;
mod events;
mod facts;
mod framer;
mod h264;
mod hevc;
mod messages;
mod mpeg2;
mod recovery;
mod refs;
mod startcode;
mod syntax;
mod timing;

pub use audio::{AudioFrame, AudioFramer, MAX_AUDIO_FRAME_BYTES, audio_framer, ticks_for_samples};
pub use buffers::{BufferDecl, BufferEntry, BufferPicture, BufferWalker, FixedRate, HrdDecl};
pub use decl::{
    ColourDesc, DECL_FIELDS, StreamDecl, TimingDecl, param_diff, param_set_ids, sequence_units,
    stream_decl, timing_decl,
};
pub use detect::{detect_es, rap_kind};
pub use events::{EsEvent, FaultEvent, ParamSetEvent, fault_message, is_missing_set, sub_family};
pub use facts::{ActiveIds, ContainerHdr, active_ids, sps_vps_id, video_facts};
pub use ma_core::{AudioCodec, BufferingPeriod, Codec, InitialDelay, ParamKind, PictureType};
pub use messages::{MESSAGES, SYNTAX_EVENTS_LOST};
pub use recovery::{DecodeOrderSearch, MAX_RECOVERY_FRAMES, RecoverySearch};
pub use refs::RefsWalker;
pub use syntax::{
    ActiveParam, AuData, AuSyntax, AuUnit, ColorTracker, DeclaredColors, MAX_DETAILED_NODES,
    MAX_DETAILED_UNITS, PocWalker, StoredParam, SyntaxContext, UnitRead, au_data, au_syntax, units,
};
pub use timing::{AuTiming, au_timing, au_timings};

/// Octets gardés au plus pour une SEI, un AUD, une unité MPEG-2 hors tranche et toute unité
/// qui n'est ni un jeu de paramètres ni une tranche.
pub const MAX_HEADER_BYTES: usize = 4096;

/// Octets gardés au plus pour un VPS, un SPS ou un PPS (D2) ; un jeu qui atteint la borne est
/// lu jusqu'à elle, comme coupé, et signalé (`syn-unit-too-long`) : une fois stocké, un jeu
/// d'exactement cette taille ne se distingue pas d'un jeu coupé (`kept_whole`).
pub const MAX_PARAM_SET_BYTES: usize = 65_536;

/// Vrai si une unité gardée sur `kept` octets (de `len`), qui sera stockée en jeu de paramètres
/// sous la borne `cap`, est lue entière. Une unité qui atteint la borne est lue coupée, même si
/// elle y tient exactement : la lecture à la demande de sa copie stockée ne peut pas faire la
/// différence, et les deux lectures doivent donner les mêmes fautes.
pub(crate) fn kept_whole(kept: usize, len: u64, cap: usize) -> bool {
    kept as u64 == len && kept < cap
}

/// Octets gardés au plus pour une tranche H.264 ou HEVC en niveau [`SyntaxLevel::Full`] (D2) :
/// tables de pondération et environ 250 points d'entrée HEVC ; au-delà, l'en-tête est lu
/// jusqu'à la borne, sans faute.
pub(crate) const MAX_SLICE_HEADER_BYTES: usize = 1_024;

/// Octets gardés au plus pour une tranche H.264 ou HEVC en niveau [`SyntaxLevel::IndexOnly`].
pub(crate) const INDEX_ONLY_SLICE_BYTES: usize = 64;

/// Octets gardés au plus pour une tranche MPEG-2 (jusqu'à `quantiser_scale_code`).
pub(crate) const MAX_MPEG2_SLICE_BYTES: usize = 16;

/// Ce que le découpeur lit et signale.
///
/// **Un seul défaut** : `SyntaxLevel::default()` est `IndexOnly`, comme
/// `IndexOptions::default()`, `TsFile::start`, `EsFile::start` et [`framer`], et comme le
/// registre de `ma-open` (`Registry::mvp`, `OpenOptions::default`), qui lance le contrôle à la
/// demande (`DEFAULT_SYNTAX_LAUNCH`). `Full` coûte 12 % d'indexation sur `uhd_big`
/// (`docs/10-mesures-m4.md` §1.3) : un appelant le demande explicitement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyntaxLevel {
    /// Jeux de paramètres et 1re tranche de chaque AU (sur 64 octets) ; aucune faute rendue.
    #[default]
    IndexOnly,
    /// Jeux de paramètres et en-tête de chaque tranche ; fautes rendues (D4).
    Full,
}

/// Réglages du découpeur.
#[derive(Debug, Clone, Copy, Default)]
pub struct FramerOptions {
    pub syntax: SyntaxLevel,
}

/// Unités de paramètres présentes dans une AU (ensemble de bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ParamSet(u8);

impl ParamSet {
    pub const EMPTY: ParamSet = ParamSet(0);
    /// HEVC : NAL 32.
    pub const VPS: ParamSet = ParamSet(1);
    /// H.264 : NAL 7 ; HEVC : NAL 33.
    pub const SPS: ParamSet = ParamSet(1 << 1);
    /// H.264 : NAL 8 ; HEVC : NAL 34.
    pub const PPS: ParamSet = ParamSet(1 << 2);
    /// H.264 : NAL 6 ; HEVC : NAL 39 et 40.
    pub const SEI: ParamSet = ParamSet(1 << 3);
    /// Délimiteur d'AU (H.264 : NAL 9 ; HEVC : NAL 35).
    pub const AUD: ParamSet = ParamSet(1 << 4);
    /// MPEG-2 : `sequence_header` (`B3`).
    pub const SEQ_HEADER: ParamSet = ParamSet(1 << 5);
    /// MPEG-2 : `sequence_extension` (`B5`, identifiant 1).
    pub const SEQ_EXT: ParamSet = ParamSet(1 << 6);
    /// MPEG-2 : `group_of_pictures_header` (`B8`).
    pub const GOP_HEADER: ParamSet = ParamSet(1 << 7);

    /// Vrai si toutes les unités de `p` sont présentes.
    #[must_use]
    pub fn contains(self, p: ParamSet) -> bool {
        self.0 & p.0 == p.0
    }

    /// Ajoute les unités de `p`.
    pub fn insert(&mut self, p: ParamSet) {
        self.0 |= p.0;
    }

    /// Étiquettes à afficher (NAV.THUMB.02) : `VPS`, `SPS`, `PPS`, `SEI` pour H.264 et HEVC,
    /// `SH`, `GH` pour MPEG-2, dans cet ordre. Le délimiteur d'AU et l'extension de séquence ne
    /// sont pas étiquetés.
    #[must_use]
    pub fn labels(self, codec: Codec) -> Vec<&'static str> {
        let table: &[(ParamSet, &'static str)] = match codec {
            Codec::H264 | Codec::Hevc => &[
                (Self::VPS, "VPS"),
                (Self::SPS, "SPS"),
                (Self::PPS, "PPS"),
                (Self::SEI, "SEI"),
            ],
            Codec::Mpeg2 => &[(Self::SEQ_HEADER, "SH"), (Self::GOP_HEADER, "GH")],
        };
        table
            .iter()
            .filter(|(p, _)| self.contains(*p))
            .map(|&(_, l)| l)
            .collect()
    }
}

/// Structure de l'image portée par l'AU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Field {
    /// Image entière (y compris MBAFF), ou structure inconnue.
    #[default]
    Frame,
    Top,
    Bottom,
}

/// Classe de point d'accès aléatoire lue dans l'AU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RapClass {
    #[default]
    None,
    /// H.264 : NAL 5 ; HEVC : NAL 19 et 20.
    Idr,
    /// HEVC : NAL 21.
    Cra,
    /// HEVC : NAL 16 à 18.
    Bla,
    /// H.264 : image codée non IDR (I, P ou B) précédée d'un SEI « recovery point » (valeur brute
    /// de `recovery_frame_cnt`, et `broken_link_flag`). Le décodage peut y démarrer, mais les
    /// images de la fenêtre de reprise ne sont correctes qu'à sa fin ; avec `broken_link`, elles
    /// sont non décodables.
    Recovery { frame_cnt: u32, broken_link: bool },
    /// HEVC : image ni IRAP ni de tête (RASL, RADL) précédée d'un SEI « recovery point »
    /// (`recovery_poc_cnt`, un écart de POC, négatif si des images sorties avant celle-ci sont
    /// déjà correctes ; `broken_link_flag`). R se cherche par POC ([`RecoverySearch`]).
    /// `exact` : `exact_match_flag`.
    PocRecovery {
        poc_cnt: i32,
        broken_link: bool,
        exact: bool,
    },
    /// MPEG-2 : image I précédée, dans la même AU, d'un en-tête de séquence ou de GOP.
    Intra { closed_gop: bool, broken_link: bool },
}

impl RapClass {
    /// Le décodage peut démarrer ici : tout point d'accès, sauf un point de reprise HEVC approché
    /// (`exact_match_flag` = 0), dont les images restent différentes de celles du flux entier.
    #[must_use]
    pub fn is_start(self) -> bool {
        !matches!(
            self,
            RapClass::None | RapClass::PocRecovery { exact: false, .. }
        )
    }
}

/// Image de tête (HEVC), lisible dans l'AU : d'une IRAP, d'après son type de NAL ; d'un point de
/// reprise exact, d'après son POC, inférieur à celui du point (un point approché n'est pas un
/// départ : les images qui le précèdent se décodent comme s'il n'y était pas).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NalLeading {
    /// RASL (NAL 8 et 9), ou image sortie avant la reprise.
    Skippable,
    /// RADL (NAL 6 et 7), ou image d'avant le point que la reprise couvre (`recovery_poc_cnt`
    /// négatif).
    Decodable,
}

/// Unités de fin portées par l'AU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AuEnds {
    /// H.264 : NAL 10 ; HEVC : NAL 36 ; MPEG-2 : `sequence_end_code` (`B7`).
    pub end_of_seq: bool,
    /// H.264 : NAL 11 ; HEVC : NAL 37.
    pub end_of_stream: bool,
}

impl AuEnds {
    /// Fins de l'une ou l'autre de deux AU (paire de champs).
    #[must_use]
    pub fn or(self, other: AuEnds) -> AuEnds {
        AuEnds {
            end_of_seq: self.end_of_seq || other.end_of_seq,
            end_of_stream: self.end_of_stream || other.end_of_stream,
        }
    }
}

/// `PicOrderCntVal` d'une image HEVC, comparable au sein d'une séquence vidéo codée seulement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Poc {
    /// Rang de la séquence vidéo codée (CVS) depuis le début du découpage.
    pub cvs: u32,
    pub value: i32,
}

/// Métadonnées d'une AU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuMeta {
    /// Type de la 1re tranche (P si inconnu, I pour une IRAP HEVC dont le PPS est inconnu).
    pub picture: PictureType,
    pub rap: RapClass,
    /// HEVC seulement.
    pub leading: Option<NalLeading>,
    /// H.264 : `nal_ref_idc != 0` ; HEVC : pas une sous-couche non référence ; MPEG-2 : I ou P.
    ///
    /// HEVC : une image `_N` (`TRAIL_N`, `RASL_N`…) n'est non référence que pour sa propre
    /// sous-couche ; si son `TemporalId` est inférieur au maximum, elle peut servir de référence
    /// aux sous-couches supérieures. Ce champ est informatif : il ne doit pas servir à sauter des
    /// images au décodage.
    pub reference: bool,
    pub params: ParamSet,
    pub field: Field,
    /// H.264 seulement, si le SPS et le PPS de la 1re tranche sont connus.
    pub frame_num: Option<u32>,
    /// Type de NAL de la 1re tranche (H.264, HEVC) ; 0 pour MPEG-2 ou sans tranche.
    pub first_vcl_type: u8,
    /// Sous-titres CEA-608/708 présents : SEI `user_data_registered_itu_t_t35` « GA94 » de type
    /// 3 (H.264 NAL 6, HEVC NAL 39), ou `user_data` MPEG-2 qui commence par « GA94 » 0x03,
    /// suivis d'un `cc_data` avec `process_cc_data_flag` à 1 et `cc_count` non nul. Seuls les
    /// octets gardés du NAL ([`MAX_HEADER_BYTES`]) sont lus.
    pub captions: bool,
    /// Fin de séquence ou de flux.
    pub ends: AuEnds,
    /// HEVC seulement, si le SPS et le PPS du 1er segment sont connus. Sert à résoudre les points
    /// de reprise pendant l'indexation ; n'est pas indexé.
    pub poc: Option<Poc>,
    /// Durée affichée, en trames (une trame : une demi-période d'image) ; 0 : inconnue, sinon 1 à
    /// 6. H.264, HEVC : `pic_struct` si le SPS l'annonce, sinon 2 pour une image, 1 pour un champ
    /// seul ; MPEG-2 : H.262 C.9 à C.12.
    pub display_fields: u8,
    /// HEVC codé en images entières : `pic_struct`, si le SPS l'annonce (0 et 3 à 8).
    pub pic_struct: Option<u8>,
}

impl Default for AuMeta {
    fn default() -> Self {
        Self {
            picture: PictureType::P,
            rap: RapClass::None,
            leading: None,
            reference: false,
            params: ParamSet::EMPTY,
            field: Field::Frame,
            frame_num: None,
            first_vcl_type: 0,
            captions: false,
            ends: AuEnds::default(),
            poc: None,
            display_fields: 0,
            pic_struct: None,
        }
    }
}

/// Frontières d'une AU, en octets depuis le premier `push` ; `end` est exclusif. Une AU s'étend
/// jusqu'au début de la suivante (octets nuls de fin compris).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuBoundary {
    pub start: u64,
    pub end: u64,
    pub meta: AuMeta,
    /// Faux : aucune tranche lue (MPEG-2 : aucun en-tête d'image). En H.264 et HEVC, seulement après
    /// une perte ([`AuFramer::lose`]).
    pub start_read: bool,
    /// Code de début de cette 1re tranche (ou de l'en-tête d'image) ; `end` si rien n'est lu.
    pub read_at: u64,
}

/// Découpeur d'AU en flux.
pub trait AuFramer: Send {
    /// Pousse les octets suivants du flux ; les AU terminées sont ajoutées à `out`. Une AU est
    /// émise quand le premier NAL de la suivante est complet (au code de début d'après).
    fn push(&mut self, data: &[u8], out: &mut Vec<AuBoundary>);
    /// Des octets manquent ici, entre ceux déjà poussés et les suivants : l'AU ouverte est entamée.
    /// Entamée et sans tranche, elle est close au délimiteur suivant, ou à la première unité qui
    /// ouvre une image au début d'un PES ([`AuFramer::pes_start`]), sauf si elle a elle-même
    /// commencé par un délimiteur ; sinon elle le serait dans l'image suivante.
    fn lose(&mut self);
    /// Un PES où une image doit commencer (il porte un PTS) commence ici. Sans effet si rien n'est
    /// entamé. Ne pas le signaler pour un PES sans PTS : il peut continuer l'image d'avant.
    fn pes_start(&mut self);
    /// Fin du flux : émet la dernière AU.
    fn finish(&mut self, out: &mut Vec<AuBoundary>);
    /// Événements produits depuis le dernier appel, dans l'ordre du flux. Ceux d'une AU H.264
    /// ou HEVC sont retenus jusqu'à la lecture de sa 1re tranche (ou à la fin de l'AU) : la
    /// redéfinition d'un SPS ou d'un VPS ne se juge qu'à ce moment, et sa faute prend la place
    /// du jeu. Le résultat ne dépend pas du découpage des `push`.
    ///
    /// Contrat : l'appelant vide la file après chaque `push` et après `finish`. Elle garde au
    /// plus 4 096 événements et 4 Mio d'octets de jeux ; au-delà, les événements sont perdus et
    /// comptés ([`AuFramer::dropped_events`]). Une faute perdue n'est pas tenue pour rendue
    /// (D4 b et c) ; un jeu perdu n'est pas tenu pour reçu : il sera rendu à sa prochaine
    /// réception, même identique.
    fn events(&mut self, out: &mut Vec<EsEvent>);
    /// Événements perdus depuis le début, file pleine (voir [`AuFramer::events`]).
    fn dropped_events(&self) -> u64;
    /// Le premier point d'accès du flux commence à l'offset d'ES `at` (`u64::MAX` : pas encore atteint). Avant
    /// lui, un jeu absent ([`is_missing_set`]) est signalé à chaque AU, sans épuiser le signalement unique de
    /// (D4 c). Sans appel, tout le flux est tenu pour lisible.
    fn access_from(&mut self, at: u64);
}

/// Découpeur pour `codec`, niveau par défaut ([`SyntaxLevel::IndexOnly`]).
#[must_use]
pub fn framer(codec: Codec) -> Box<dyn AuFramer> {
    framer_with(codec, FramerOptions::default())
}

/// Découpeur pour `codec`, avec ses réglages.
#[must_use]
pub fn framer_with(codec: Codec, opts: FramerOptions) -> Box<dyn AuFramer> {
    let level = opts.syntax;
    match codec {
        Codec::H264 => Box::new(framer::Framer::new(h264::H264::new(level))),
        Codec::Hevc => Box::new(framer::Framer::new(hevc::Hevc::new(level))),
        Codec::Mpeg2 => Box::new(framer::Framer::new(mpeg2::Mpeg2::new(level))),
    }
}

/// Vrai si `unit_type` (type de NAL, octet de code de début MPEG-2) est une tranche : H.264
/// NAL 1 et 5 (les partitions 2 à 4 sont listées sans être lues), HEVC NAL 0 à 9 et 16 à 21
/// (les types VCL réservés, que le décodeur ignore, sont listés sans être lus), MPEG-2 codes
/// `01` à `AF`. Classification du découpeur et des arbres à la demande.
#[must_use]
pub fn is_slice(codec: Codec, unit_type: u8) -> bool {
    startcode::is_slice(codec, unit_type)
}

/// Position du premier octet après l'en-tête de NAL de la première tranche de l'AU (NAL H.264
/// 1 ou 5, NAL HEVC 0 à 9 et 16 à 21, code de tranche MPEG-2 `01` à `AF`), ou `None` sans
/// tranche.
#[must_use]
pub fn first_slice_payload_offset(codec: Codec, au: &[u8]) -> Option<usize> {
    startcode::first_slice_payload_offset(codec, au)
}
