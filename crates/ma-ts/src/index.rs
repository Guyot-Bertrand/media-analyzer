//! Indexeur progressif : un seul passage sur le fichier, à mémoire bornée.
//!
//! Pour chaque PID vidéo analysé de la structure courante, les PES sont assemblés
//! ([`PesAssembler`]), découpés en AU par `ma-es`, puis les AU deviennent des entrées d'index
//! ([`FrameEntry`] et [`AuInfo`]). Un préfixe stable de ces entrées est publié dans un
//! [`TsIndex`] partagé, lisible pendant l'indexation.
//!
//! # Correspondance entre l'ES et le fichier
//!
//! `ma-es` compte ses frontières en octets d'ES depuis le premier `push`. Chaque PID garde une
//! table bornée des chunks récents (offset d'ES, [`EsPos`], longueur, PES, trou) : l'octet `n`
//! d'un chunk est à `chunk.pos + n`, ce que [`crate::read_es`] sait rejouer. Une fin d'AU est
//! exprimée sur le chunk de son dernier octet (`skip` de ce chunk + longueur prise), jamais sur
//! le chunk suivant. La table est purgée dès que les AU qui la référencent sont émises ; elle
//! couvre au plus `2 × MAX_AU_BYTES` d'ES.
//!
//! # Règles
//!
//! - **PTS** : celui d'un PES s'applique à la 1re AU qui commence dans ce PES, sauf si un trou
//!   sépare le début du PES de celui de l'AU (le PTS peut alors être celui d'une AU perdue).
//!   Le DTS est déroulé avec le PTS (`DTS = PTS` quand le PES n'en porte pas). Une AU sans PTS
//!   (`ts-au-no-pts`) reçoit un DTS estimé, DTS de l'entrée précédente + une durée d'image (voir
//!   R20), et un PTS = ce DTS + l'écart PTS − DTS de la dernière entrée réelle du même genre
//!   (point d'accès, image de référence, image non de référence) : dans un GOP I P B B, une B
//!   sans PTS prend la place qui suit la B précédente, une P celle qui suit la P précédente
//!   d'autant d'images. Le PTS est augmenté de 1 tant qu'il existe parmi les PTS récents.
//!   Limite : avec une pyramide de B ou des GOP ouverts, les images de référence n'ont pas
//!   toutes le même écart PTS − DTS ; un PTS estimé peut alors s'écarter du vrai de moins de M
//!   images (M : distance entre deux images d'ancrage), sans perdre l'unicité ni l'ordre R20.
//!   En tête d'un segment (ou du flux), avant son 1er instant réel, l'estimation part de 0, jamais
//!   de l'ancien repère ; au 1er instant réel, la tête est recalée dessus d'un même décalage
//!   (sa dernière entrée une durée d'image avant lui en décodage) : le PTS d'index du segment
//!   suit alors le précédent sans trou. Exception : une coupe décidée dans la tête (au moins
//!   trois RAP sans PTS, ou coupe forcée) la fige ; elle garde ses PTS depuis 0, et R20 garde
//!   l'index unique et croissant.
//! - **Champs** : deux AU consécutives et contiguës `Top`/`Bottom` complémentaires (H.264 :
//!   même `frame_num`) forment une entrée (`fields = 2`).
//! - **RAP** et **images de tête** : voir `EntryBuilder` (même module).
//! - **`damaged`** (R12) : un trou (rupture de continuité, TEI, brouillage, PES sauté) ne
//!   réinitialise pas le découpeur : les octets suivants sont poussés à la suite et toute AU qui
//!   chevauche le trou (`start < trou <= end`) est marquée `damaged`. Elle reste dans l'index,
//!   avec ses octets restants. Compromis : des octets recollés de part et d'autre du trou peuvent
//!   former un faux `00 00 01` (une AU de trop, `damaged`).
//! - **Début perdu** (`ts-picture-start-lost`, [`LostWhy::SliceStart`]) : le découpeur, prévenu de
//!   la perte, rend l'AU ouverte dont aucune tranche n'est lue au lieu de la fondre dans la
//!   suivante. Sans délimiteur ni en-tête reçu, c'est le PES qui la révèle : un PTS annonce une
//!   image qui commence dans son PES (H.222.0 §2.4.3.7) ; si des octets y manquent et qu'aucune
//!   AU n'y commence, une entrée prend ses octets, ôtés à l'AU d'avant. Un PES sans PTS n'en donne
//!   jamais : il peut continuer une image. L'entrée a les horodatages lus, un type inconnu, et ne
//!   compte que comme image de référence d'un point de reprise. Dans une vidéo codée par champs,
//!   elle est un champ si sa voisine, la parité ou l'écart des PTS le disent : l'image reste une
//!   seule entrée, au début perdu si ses deux champs le sont, sinon abîmée ; de type inconnu si
//!   seul un 2e champ P est lu (il suit un I ou un P). Des paquets embrouillés seuls ne
//!   sont pas une perte : rien de cela ne joue.
//! - **Images perdues** (`ts-picture-missing`, module `lost`) : une perte qui emporte un début de PES
//!   laisse un écart dans les DTS. Une porte (`Gate`) retient alors les AU qui suivent, compte les
//!   images qui manquent et les place d'après les PTS vides ; chacune fait une entrée, qui n'apprend
//!   rien aux autres. Nombre incertain : une seule entrée, au PTS inconnu, sous une clé interne.
//! - **Tête** (`ts-capture-starts-mid-picture`, [`LostWhy::CaptureStart`]) : les octets d'une vidéo reçus
//!   avant son premier début de PES sont la fin d'une image : une entrée, la 1re du décodage. Son PTS est
//!   inconnu (module `lost`) : elle est présentée avant toutes les autres, dont aucune ne change. Raison
//!   [`LostWhy::PesStart`] si quelque chose, sur un PID quelconque, a pu être perdu ou n'a pas pu être lu
//!   avant elle : son début en est peut-être. Une perte entre elle et le premier début de PES fait une
//!   2e entrée, au nombre d'images inconnu. Raison
//!   [`LostWhy::BeforePmt`] si le début de cette image a pu être reçu sans être lu : début de PES vu
//!   avant la PMT, ou vidéo déclarée en cours de fichier ; [`LostWhy::NearPmt`] si les PCR disent cette PMT
//!   reçue moins de 0,5 s après le début du fichier, sans perte devant l'image ni changement ou recul de
//!   l'horloge (`StartClock`). Rien après une jonction déclarée, ni pour un PID qui revient. Les images reçues avant la PMT ne sont que comptées (`ts-pictures-before-pmt`).
//! - **Segments de PTS** (R14) : un RAP dont le PTS recule de plus d'1 s sous le maximum du
//!   segment, ou le 1er RAP commencé à partir du paquet d'un `discontinuity_indicator` sur le
//!   PID de PCR du programme (un RAP de l'ancienne base encore en cours n'en est pas), ouvre un
//!   nouveau segment (`ts-pts-discontinuity`) ; le déroulement 33 bits du PTS repart alors de
//!   zéro (un saut de discontinuité n'est pas pris pour un bouclage). Les segments se suivent en
//!   ordre de décodage ; `pres_idx` est le rang dans (segment, PTS). Un PID qui revient repart
//!   dans un nouveau segment. Limite acceptée : un multiplexeur non conforme qui fait commencer
//!   l'AU du RAP de la nouvelle base avant le paquet marqué laisse ce RAP dans l'ancien segment
//!   (le segment s'ouvre au RAP suivant) ; seule la règle du recul de plus d'1 s le rattrape.
//!   Avancer la règle au paquet de début de l'AU qui contient le paquet marqué rendrait le cas
//!   inverse (RAP de l'ancienne base encore en cours) : les deux ne se distinguent pas sans lire
//!   les PTS, ce que fait déjà la règle du recul.
//! - **PTS de l'index** (R20) : [`FrameEntry::pts`] est unique dans l'index d'un PID et
//!   strictement croissant avec `pres_idx`. À la publication, chaque segment est décalé pour que
//!   sa 1re image (en présentation) suive d'une durée d'image le dernier PTS publié. Cette durée
//!   est lue avant le segment, jamais à la publication (l'index ne dépend pas de la cadence de
//!   publication) : la plus petite de deux médianes sur le segment précédent, celle des écarts
//!   positifs entre ses 16 derniers PTS réels lus, triés, et celle des écarts de DTS par image
//!   entre ses 16 dernières entrées réelles (seulement si le segment a porté un DTS explicite ou
//!   n'a pas d'image B : sans DTS, des B disent un flux réordonné où `DTS = PTS` est faux) ; à
//!   défaut (moins de deux instants réels), la dernière durée connue de la piste (ou du PID
//!   avant son départ s'il revient), 3600 s'il n'y en a jamais eu. Un PTS qui ne dépasserait
//!   pas le précédent (PTS réel répété, PTS estimé retombé sur un PTS sorti des 256 récents,
//!   images de part et d'autre d'une coupe forcée) devient ce précédent + 1. Le PTS du
//!   flux, déroulé dans son segment, reste dans [`AuInfo::pts_raw`] (le DTS est dans le même
//!   repère) : c'est lui qu'on affiche.
//! - **Préfixe publié** : L est le plus grand index de décodage d'un RAP r tel qu'un RAP
//!   postérieur à r soit vu (ou que r ouvre un segment), que `max(PTS de [début du segment de
//!   r, r)) < min(PTS de [r, fin du segment de r))` et que les `Recovery` de [0, r) soient
//!   résolus **dans [0, r)** (leur R aussi : `pres(R)` est alors définitif ; un `Recovery` non
//!   résolu à la fin de son segment l'est jusqu'à cette fin). En fin de fichier, L couvre tout.
//!   L est décidé à l'ajout d'un RAP ou à la résolution d'un point de reprise, jamais à la
//!   publication : une publication envoie les coupes décidées, chacune triée à part, et l'index
//!   ne dépend pas de la cadence. Une entrée publiée ne change plus. L'examen est incrémental
//!   (`PrefixScan`, R16) : chaque entrée est examinée une fois à son ajout, les RAP candidats
//!   sont retirés dès qu'un PTS les invalide ; une coupe forcée le reprend à zéro.
//! - **Mémoire bornée sur entrée hostile** (R15) : au-delà de 4096 entrées ou 64 Mio d'ES en
//!   attente **après la dernière coupe décidée**, coupe forcée au dernier RAP vu, ou à défaut
//!   tout le lot (`ts-index-forced-publish`) ; au-delà de 4096 entrées ou 64 Mio en attente en
//!   tout, les coupes décidées sont publiées sans message.
//!   Un lot forcé est trié comme les autres, par (segment, PTS du flux) (R23) : un vrai décodeur
//!   sort ses images dans cet ordre, et un ordre de décodage donnerait aux P suivies de B un PTS
//!   d'index que le Navigator refuserait. Seules les images autour de la coupe, sur la
//!   profondeur de réordonnancement, gardent un ordre approximatif ; `recovery_frame_cnt` est
//!   borné à 256 ; chunks, PES et trous sont bornés en nombre (PES sans octet remplacés, trous
//!   consécutifs fusionnés).
//!
//! # Base de travail (M2b)
//!
//! Chaque [`TsIndex`] écrit dans une base jetable ([`Store`]) : seule la table compacte
//! ([`FrameIndex`], au plus 16 octets par image) reste en mémoire ; le détail d'une entrée
//! ([`Record`] sérialisé sur [`RECORD_BYTES`] octets), les PCR et les messages vont en base.
//!
//! - **Publication** (C14) : un lot est d'abord publié en mémoire, sous le verrou d'écriture
//!   (table compacte, traîne du détail, segments), puis envoyé à l'écrivain **hors du verrou**
//!   (`Store::put_frames`). La navigation lit le détail dans la traîne tant qu'il n'est pas
//!   validé, puis en base, sans jamais attendre l'écrivain ; seule la contre-pression de la file
//!   d'écriture ralentit l'indexeur (borne de la mémoire), jamais la lecture d'une image publiée.
//! - **Fin d'indexation** : le puits de messages est vidé et validé (C9), puis `Store::flush`,
//!   puis la traîne est libérée (`release_committed`) ; `progress().complete` n'est publié
//!   qu'ensuite. Une erreur de la base arrête l'indexation (`IndexError::Store`).
//! - **Messages** : jamais envoyés sous le verrou (l'envoi peut bloquer).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{
    Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak,
};
use std::thread::JoinHandle;
use std::time::Duration;

use ma_core::descriptors::{TimingDescriptors, VideoDescriptors};
use ma_core::{
    Cause, Codec, CountDoubt, DependsOn, DiscCursor, Discontinuities, Family, FrameEntry,
    Integrity, Leading, LostCount, LostStart, LostWhy, Message, MessageSink, Param, PictureType,
    Progress, RapKind, Severity, Signal, StampFlags, StampSource, TsUnwrapper,
};
use ma_es::{
    AuBoundary, AuEnds, AuFramer, AuMeta, EsEvent, Field, FramerOptions, NalLeading, ParamSet, Poc,
    RapClass, RecoverySearch, SyntaxLevel,
};
use ma_io::{IoError, ReadAt};
use ma_store::{
    Detail, FrameIndex, ParamSetRow, PcrRow, ReadLane, RunReporter, RunStatus, Store, StoreError,
    StoreSink, TrackRow,
};

use crate::bad_sync::{BadSyncRun, HeldSlot, continues};
use crate::clock::{ArrivalClock, PCR_WRAP};
use crate::epochs::{Epoch, Epochs};
use crate::es_read::{EsMap, read_entry, read_es_across};
use crate::file::{BaseGuard, WeakGuard};
use crate::loss::{Loss, LossTracker};
use crate::lost::{CutHead, Gate, HeadLoss, HeadPicture, Hole, Item, LostPicture};
use crate::messages::{
    AU_NO_PTS, AU_TOO_LARGE, AU_UNRESOLVED, CAPTURE_STARTS_MID_PICTURE, CC_GAP, FORCED_PUBLISH,
    PICTURE_MISSING, PICTURE_MISSING_ABOUT, PICTURE_MISSING_UNKNOWN, PICTURE_START_LOST,
    PICTURES_BEFORE_PMT, PTS_DISCONTINUITY,
};
use crate::observe::{Checks, FrameLookup, Observers, PacketObserver, PendingObservers, status_of};
use crate::packet::{AdaptationField, PacketFormat};
use crate::pes::{EsChunk, EsPos, Head, MAX_AU_BYTES, PesAssembler, PesStart};
use crate::scan::{PacketScanner, ScanEvent, ScannedPacket};
use crate::structure::{EsInfo, Program, StructureBuilder, TsStructure};
use crate::syntax::{BytePos, SyntaxEvents};
use crate::tables::StreamKind;
use crate::taint::{Harm, Picture, Taint};
use crate::tracks::Units;

const SUB_FAMILY: &str = "index";
/// Écart de PTS par défaut entre deux AU (25 images/s).
const DEFAULT_PTS_STEP: i64 = 3600;
/// PTS et écarts de DTS retenus pour la durée d'image.
const PTS_DIFFS: usize = 16;
/// PTS récents gardés pour rendre un PTS estimé unique.
const RECENT_PTS: usize = 256;
/// Octets d'ES couverts au plus par la table des chunks d'un PID.
const CHUNK_WINDOW: u64 = 2 * MAX_AU_BYTES as u64;
/// Chunks gardés au plus (une fenêtre de paquets pleins) : borne aussi les PES gardés.
const MAX_CHUNKS: usize = (CHUNK_WINDOW / 184) as usize;
/// Trous gardés au plus.
const MAX_GAPS: usize = 4096;
/// Entrées en attente de publication au plus, et leurs octets d'ES (au-delà : coupe forcée).
const MAX_PENDING: usize = 4096;
const MAX_PENDING_BYTES: u64 = 64 << 20;
/// PCR en attente de publication au plus (au-delà : versés à l'index sans attendre).
const MAX_PCR_PENDING: usize = 4096;
/// AU au début perdu retenues au plus, tant que la structure (images ou champs) est inconnue.
const MAX_HELD: usize = 8;
/// Époques PCR gardées au plus par programme (au-delà : aucune nouvelle, la dernière s'étend).
pub(crate) const MAX_EPOCHS_PER_PROGRAM: usize = 4096;
/// Changements de PID du PCR suivis au plus par vidéo ([`TsIndex::pcr_pids`]).
pub const MAX_PCR_PIDS: usize = MAX_EPOCHS_PER_PROGRAM;
/// Recul du PTS d'un RAP sous le maximum du segment qui ouvre un nouveau segment (1 s).
pub(crate) const SEGMENT_BACKSTEP: i64 = 90_000;
const PID_COUNT: usize = 8192;
const MASK_33: u64 = (1 << 33) - 1;
/// `Record::pts_raw` d'une tête, tant que les images du segment ne sont pas décidées : il
/// n'empêche aucune coupe. La décision le remplace par une clé (`EntryBuilder::mark`).
const UNPLACED: i64 = i64::MIN;
const PANICKED: IoError = IoError::InvalidData(IoError::INDEX_PANIC);

/// Description d'une AU indexée (une entrée : deux AU pour une paire de champs).
///
/// `Debug` n'écrit `integrity`, `pts_source`, `dts_estimated` et `depends_on` que s'ils disent plus
/// que `damaged`, `pts_estimated` et `dts`, et jamais `reference` : le texte d'une image ordinaire
/// ne change pas.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // propriétés indépendantes, une par champ
pub struct AuInfo {
    /// Premier octet (voir [`EsPos`]).
    pub start: EsPos,
    /// Fin exclusive, exprimée sur le paquet du dernier octet (`skip` > 0).
    pub end: EsPos,
    /// Octets d'ES de l'entrée.
    pub size: u32,
    /// PTS de l'index (90 kHz), égal à [`FrameEntry::pts`] : unique, croissant avec `pres_idx`
    /// (voir le module). Ce n'est pas le PTS du flux : à ne pas afficher.
    pub pts: i64,
    /// PTS du flux déroulé dans son segment (estimé si `pts_estimated`) : celui qu'on affiche.
    pub pts_raw: i64,
    /// DTS déroulé, dans le repère de `pts_raw` ; égal à `pts_raw` quand le PES n'en porte pas ;
    /// `None` pour un PTS estimé.
    pub dts: Option<i64>,
    /// `pts_source != StampSource::Read`.
    pub pts_estimated: bool,
    /// Des octets de l'entrée ont été perdus (rupture de continuité, TEI, brouillage) :
    /// `integrity != Integrity::Whole`.
    pub damaged: bool,
    pub params: ParamSet,
    /// Offset du paquet qui porte le début du PES où l'entrée commence.
    pub pes_packet: u64,
    /// Numéro du paquet `start.packet_offset` (depuis le début de l'indexation).
    pub packet_index: u64,
    /// Type de NAL de la 1re tranche (0 pour MPEG-2).
    pub nal_type: u8,
    /// 1, ou 2 pour une paire de champs.
    pub fields: u8,
    /// Sous-titres CEA-608/708 présents dans l'entrée ([`AuMeta::captions`], d'un des champs).
    pub captions: bool,
    /// `random_access_indicator` du paquet qui porte l'en-tête du PES dont l'entrée est la 1re AU,
    /// comme le PTS ; `None` sinon (autre AU commencée avant elle dans le PES, ou octets perdus
    /// depuis le début du PES).
    pub random_access: Option<bool>,
    /// Fins de séquence et de flux portées par l'entrée ([`AuMeta::ends`], d'un des champs).
    pub ends: AuEnds,
    /// Horodatages que porte le PES de l'entrée, dont elle est la 1re AU. `pts()` équivaut à
    /// `!pts_estimated` : pour une paire de champs dont seul le 2e est daté, ce sont les siens.
    /// Ni `own_pes()` ni horodatage : l'entrée suit une autre AU dans son PES, ou une perte la sépare
    /// du début de ce PES.
    /// Dans ce 2e cas elle n'est pas `damaged` ; c'est en général l'entrée d'avant qui l'est.
    pub stamps: StampFlags,
    /// Durée affichée en trames ([`AuMeta::display_fields`], somme de deux champs) ; 0 : inconnue.
    pub display_fields: u8,
    /// Paquets du TS, de `packet_index` à celui qui porte le dernier octet : ce dernier a le numéro
    /// `packet_index + packet_span`.
    pub packet_span: u32,
    pub integrity: Integrity,
    /// Origine de `pts_raw`.
    pub pts_source: StampSource,
    /// DTS déduit, dans le repère de `pts_raw` ; `None` quand `dts` est présent.
    pub dts_estimated: Option<i64>,
    /// D'autres images peuvent en dépendre ([`AuMeta::reference`], d'un des champs).
    pub reference: bool,
    /// Première image perdue ou abîmée, ou segment absent, dont celle-ci dépend, depuis le point d'accès
    /// d'où elle se décode ; `None` aussi pour une entrée au début perdu.
    pub depends_on: Option<DependsOn>,
}

#[allow(clippy::missing_fields_in_debug, reason = "`reference` : voir le type")]
impl std::fmt::Debug for AuInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("AuInfo");
        d.field("start", &self.start)
            .field("end", &self.end)
            .field("size", &self.size)
            .field("pts", &self.pts)
            .field("pts_raw", &self.pts_raw)
            .field("dts", &self.dts)
            .field("pts_estimated", &self.pts_estimated)
            .field("damaged", &self.damaged)
            .field("params", &self.params)
            .field("pes_packet", &self.pes_packet)
            .field("packet_index", &self.packet_index)
            .field("nal_type", &self.nal_type)
            .field("fields", &self.fields)
            .field("captions", &self.captions)
            .field("random_access", &self.random_access)
            .field("ends", &self.ends)
            .field("stamps", &self.stamps)
            .field("display_fields", &self.display_fields)
            .field("packet_span", &self.packet_span);
        if self.integrity.is_start_lost() {
            d.field("integrity", &self.integrity);
        }
        if self.pts_source == StampSource::Unknown {
            d.field("pts_source", &self.pts_source);
        }
        if let Some(dts) = &self.dts_estimated {
            d.field("dts_estimated", dts);
        }
        if let Some(cause) = &self.depends_on {
            d.field("depends_on", cause);
        }
        d.finish()
    }
}

/// Point d'accès aléatoire stocké sur un octet (`Recovery` garde son `pres_span` à part).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RapTag {
    None,
    Idr,
    Cra,
    Bla,
    Recovery,
    /// Reprise dont le `broken_link_flag` vaut 1 (même octet que les autres, valeur 7).
    RecoveryBroken,
    /// Point de reprise approché (`exact` faux), sans et avec `broken_link_flag` : valeurs 8 et 9.
    RecoveryApprox,
    RecoveryApproxBroken,
    Intra,
    IntraClosed,
}

impl RapTag {
    fn of(kind: RapKind) -> RapTag {
        match kind {
            RapKind::None => RapTag::None,
            RapKind::Idr => RapTag::Idr,
            RapKind::Cra => RapTag::Cra,
            RapKind::Bla => RapTag::Bla,
            RapKind::Recovery {
                broken_link, exact, ..
            } => match (exact, broken_link) {
                (true, false) => RapTag::Recovery,
                (true, true) => RapTag::RecoveryBroken,
                (false, false) => RapTag::RecoveryApprox,
                (false, true) => RapTag::RecoveryApproxBroken,
            },
            RapKind::Intra { closed_gop: false } => RapTag::Intra,
            RapKind::Intra { closed_gop: true } => RapTag::IntraClosed,
        }
    }
}

const FLAG_ESTIMATED: u8 = 1;
const FLAG_DAMAGED: u8 = 2;
const FLAG_DTS: u8 = 4;
const FLAG_CAPTIONS: u8 = 8;
/// L'entrée est la 1re de son PES : `FLAG_RANDOM_ACCESS` a un sens.
const FLAG_STARTS_PES: u8 = 16;
const FLAG_RANDOM_ACCESS: u8 = 32;
const FLAG_END_OF_SEQ: u8 = 64;
const FLAG_END_OF_STREAM: u8 = 128;

/// Octet des origines ([`Record::origins`]) : origine du PTS sur deux bits, puis ces drapeaux.
const ORIGIN_PTS: u8 = 3;
/// `Record::dts` est déduit ; jamais avec `FLAG_DTS`.
const ORIGIN_DTS_ESTIMATED: u8 = 4;
const ORIGIN_REFERENCE: u8 = 8;

fn origins_of(pts: StampSource, dts_estimated: bool, reference: bool) -> u8 {
    let pts = match pts {
        StampSource::Read => 0,
        StampSource::Estimated => 1,
        StampSource::Unknown => 2,
    };
    pts | (u8::from(dts_estimated) * ORIGIN_DTS_ESTIMATED)
        | (u8::from(reference) * ORIGIN_REFERENCE)
}

/// Intégrité d'une entrée dont le début a été reçu.
fn received(damaged: bool) -> Integrity {
    if damaged {
        Integrity::Damaged
    } else {
        Integrity::Whole
    }
}

/// Origine du PTS dans l'octet des origines ; `None` : octet impossible.
fn pts_source_of(origins: u8) -> Option<StampSource> {
    if origins & !(ORIGIN_PTS | ORIGIN_DTS_ESTIMATED | ORIGIN_REFERENCE) != 0 {
        return None;
    }
    match origins & ORIGIN_PTS {
        0 => Some(StampSource::Read),
        1 => Some(StampSource::Estimated),
        2 => Some(StampSource::Unknown),
        _ => None,
    }
}

/// Drapeaux d'une entrée hors horodatage et dégâts.
fn unit_flags(captions: bool, random_access: Option<bool>, ends: AuEnds) -> u8 {
    [
        (captions, FLAG_CAPTIONS),
        (random_access.is_some(), FLAG_STARTS_PES),
        (random_access == Some(true), FLAG_RANDOM_ACCESS),
        (ends.end_of_seq, FLAG_END_OF_SEQ),
        (ends.end_of_stream, FLAG_END_OF_STREAM),
    ]
    .into_iter()
    .filter(|&(on, _)| on)
    .fold(0, |acc, (_, bit)| acc | bit)
}

/// Octets d'une ligne de détail en base : `Record` (privé) sérialisé, petit-boutiste, dans
/// l'ordre de ses champs.
pub const RECORD_BYTES: usize = 92;

/// Unités de paramètres dans l'ordre de leurs bits (sérialisation de [`ParamSet`]).
const PARAM_BITS: [ParamSet; 8] = [
    ParamSet::VPS,
    ParamSet::SPS,
    ParamSet::PPS,
    ParamSet::SEI,
    ParamSet::AUD,
    ParamSet::SEQ_HEADER,
    ParamSet::SEQ_EXT,
    ParamSet::GOP_HEADER,
];

/// Entrée stockée, compacte (96 octets) ; [`AuInfo`] et [`FrameEntry`] en sont tirés.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Record {
    start_packet: u64,
    end_packet: u64,
    /// PTS de l'index (fixé à la publication ; égal à `pts_raw` en attente).
    pts: i64,
    /// PTS du flux, déroulé dans son segment.
    pts_raw: i64,
    dts: i64,
    pes_packet: u64,
    packet_index: u64,
    size: u32,
    pres_idx: u32,
    pres_span: u32,
    packet_span: u32,
    start_skip: u16,
    end_skip: u16,
    flags: u8,
    params: ParamSet,
    nal_type: u8,
    fields: u8,
    picture: PictureType,
    rap: RapTag,
    leading: Leading,
    stamps: StampFlags,
    display_fields: u8,
    /// Intégrité : code et paquets perdus de [`Integrity::to_parts`].
    integrity: u8,
    lost_packets: u8,
    /// Voir [`origins_of`].
    origins: u8,
    /// Début perdu : le compte de [`Integrity::to_parts`] ; sinon `depends_on` ([`dependence_code`]).
    detail: u32,
}

/// `depends_on` d'une ligne de détail : 0 si rien, [`ABSENT_SEGMENT`], sinon le rang de décodage + 1.
fn dependence_code(cause: Option<DependsOn>) -> u32 {
    match cause {
        None => 0,
        Some(DependsOn::Picture(idx)) => idx.saturating_add(1).min(ABSENT_SEGMENT - 1),
        Some(DependsOn::AbsentSegment) => ABSENT_SEGMENT,
    }
}

/// Inverse de [`dependence_code`].
fn dependence_of(code: u32) -> Option<DependsOn> {
    match code {
        ABSENT_SEGMENT => Some(DependsOn::AbsentSegment),
        _ => code.checked_sub(1).map(DependsOn::Picture),
    }
}

const ABSENT_SEGMENT: u32 = u32::MAX;

/// Lecteur petit-boutiste d'une ligne de détail (aucune panique : `None` en fin de ligne).
struct RowReader<'a>(&'a [u8]);

impl RowReader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.take().map(i64::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[b]| b)
    }
}

impl Record {
    /// Ligne de détail ([`RECORD_BYTES`] octets) ajoutée à `out`.
    fn to_bytes(self, out: &mut Vec<u8>) {
        for v in [self.start_packet, self.end_packet] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.pts, self.pts_raw, self.dts] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.pes_packet, self.packet_index] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.size, self.pres_idx, self.pres_span, self.packet_span] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.start_skip, self.end_skip] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let params = PARAM_BITS
            .iter()
            .enumerate()
            .filter(|(_, p)| self.params.contains(**p))
            .fold(0u8, |acc, (i, _)| acc | (1 << i));
        let picture = match self.picture {
            PictureType::I => 0,
            PictureType::P => 1,
            PictureType::B => 2,
            PictureType::Unknown => 3,
        };
        let rap = match self.rap {
            RapTag::None => 0,
            RapTag::Idr => 1,
            RapTag::Cra => 2,
            RapTag::Bla => 3,
            RapTag::Recovery => 4,
            RapTag::Intra => 5,
            RapTag::IntraClosed => 6,
            RapTag::RecoveryBroken => 7,
            RapTag::RecoveryApprox => 8,
            RapTag::RecoveryApproxBroken => 9,
        };
        let leading = match self.leading {
            Leading::None => 0,
            Leading::Skippable => 1,
            Leading::Decodable => 2,
        };
        out.extend_from_slice(&[
            self.flags,
            params,
            self.nal_type,
            self.fields,
            picture,
            rap,
            leading,
            self.stamps.bits(),
            self.display_fields,
            self.integrity,
            self.origins,
            self.lost_packets,
        ]);
        out.extend_from_slice(&self.detail.to_le_bytes());
    }

    /// Inverse de [`Record::to_bytes`] ; `None` si la ligne n'a pas la bonne taille, porte un code
    /// inconnu ou se contredit.
    fn from_bytes(row: &[u8]) -> Option<Record> {
        if row.len() != RECORD_BYTES {
            return None;
        }
        let mut r = RowReader(row);
        let (start_packet, end_packet) = (r.u64()?, r.u64()?);
        let (pts, pts_raw, dts) = (r.i64()?, r.i64()?, r.i64()?);
        let (pes_packet, packet_index) = (r.u64()?, r.u64()?);
        let (size, pres_idx) = (r.u32()?, r.u32()?);
        let (pres_span, packet_span) = (r.u32()?, r.u32()?);
        let (start_skip, end_skip) = (r.u16()?, r.u16()?);
        let (flags, bits, nal_type, fields) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
        let mut params = ParamSet::EMPTY;
        for (i, p) in PARAM_BITS.iter().enumerate() {
            if bits & (1 << i) != 0 {
                params.insert(*p);
            }
        }
        let picture = match r.u8()? {
            0 => PictureType::I,
            1 => PictureType::P,
            2 => PictureType::B,
            3 => PictureType::Unknown,
            _ => return None,
        };
        let rap = match r.u8()? {
            0 => RapTag::None,
            1 => RapTag::Idr,
            2 => RapTag::Cra,
            3 => RapTag::Bla,
            4 => RapTag::Recovery,
            5 => RapTag::Intra,
            6 => RapTag::IntraClosed,
            7 => RapTag::RecoveryBroken,
            8 => RapTag::RecoveryApprox,
            9 => RapTag::RecoveryApproxBroken,
            _ => return None,
        };
        let leading = match r.u8()? {
            0 => Leading::None,
            1 => Leading::Skippable,
            2 => Leading::Decodable,
            _ => return None,
        };
        let (stamps, display_fields) = (StampFlags::from_bits(r.u8()?), r.u8()?);
        let (integrity, origins, lost_packets) = (r.u8()?, r.u8()?, r.u8()?);
        let detail = r.u32()?;
        let damaged = Integrity::from_parts(integrity, lost_packets, detail)? != Integrity::Whole;
        let estimated = pts_source_of(origins)? != StampSource::Read;
        if damaged != (flags & FLAG_DAMAGED != 0)
            || estimated != (flags & FLAG_ESTIMATED != 0)
            || (origins & ORIGIN_DTS_ESTIMATED != 0 && flags & FLAG_DTS != 0)
        {
            return None;
        }
        Some(Record {
            start_packet,
            end_packet,
            pts,
            pts_raw,
            dts,
            pes_packet,
            packet_index,
            size,
            pres_idx,
            pres_span,
            packet_span,
            start_skip,
            end_skip,
            flags,
            params,
            nal_type,
            fields,
            picture,
            rap,
            leading,
            stamps,
            display_fields,
            integrity,
            lost_packets,
            origins,
            detail,
        })
    }

    fn integrity(&self) -> Integrity {
        // Le code vient de `Integrity::to_parts`, ou d'une ligne que `from_bytes` a vérifiée.
        Integrity::from_parts(self.integrity, self.lost_packets, self.detail)
            .unwrap_or(Integrity::Damaged)
    }

    fn au(&self) -> AuInfo {
        let integrity = self.integrity();
        AuInfo {
            start: EsPos {
                packet_offset: self.start_packet,
                skip: self.start_skip,
            },
            end: EsPos {
                packet_offset: self.end_packet,
                skip: self.end_skip,
            },
            size: self.size,
            pts: self.pts,
            pts_raw: self.pts_raw,
            dts: (self.flags & FLAG_DTS != 0).then_some(self.dts),
            pts_estimated: self.flags & FLAG_ESTIMATED != 0,
            damaged: self.flags & FLAG_DAMAGED != 0,
            params: self.params,
            pes_packet: self.pes_packet,
            packet_index: self.packet_index,
            nal_type: self.nal_type,
            fields: self.fields,
            captions: self.flags & FLAG_CAPTIONS != 0,
            random_access: (self.flags & FLAG_STARTS_PES != 0)
                .then_some(self.flags & FLAG_RANDOM_ACCESS != 0),
            ends: AuEnds {
                end_of_seq: self.flags & FLAG_END_OF_SEQ != 0,
                end_of_stream: self.flags & FLAG_END_OF_STREAM != 0,
            },
            stamps: self.stamps,
            display_fields: self.display_fields,
            packet_span: self.packet_span,
            integrity,
            pts_source: pts_source_of(self.origins).unwrap_or(StampSource::Unknown),
            dts_estimated: (self.origins & ORIGIN_DTS_ESTIMATED != 0).then_some(self.dts),
            reference: self.origins & ORIGIN_REFERENCE != 0,
            depends_on: if integrity.is_start_lost() {
                None
            } else {
                dependence_of(self.detail)
            },
        }
    }

    fn rap_kind(&self) -> RapKind {
        match self.rap {
            RapTag::None => RapKind::None,
            RapTag::Idr => RapKind::Idr,
            RapTag::Cra => RapKind::Cra,
            RapTag::Bla => RapKind::Bla,
            RapTag::Recovery
            | RapTag::RecoveryBroken
            | RapTag::RecoveryApprox
            | RapTag::RecoveryApproxBroken => RapKind::Recovery {
                pres_span: self.pres_span,
                broken_link: matches!(
                    self.rap,
                    RapTag::RecoveryBroken | RapTag::RecoveryApproxBroken
                ),
                exact: matches!(self.rap, RapTag::Recovery | RapTag::RecoveryBroken),
            },
            RapTag::Intra => RapKind::Intra { closed_gop: false },
            RapTag::IntraClosed => RapKind::Intra { closed_gop: true },
        }
    }

    fn entry(&self, decode_idx: u32) -> FrameEntry {
        FrameEntry {
            decode_idx,
            pres_idx: self.pres_idx,
            pts: self.pts,
            picture: self.picture,
            rap: self.rap_kind(),
            leading: self.leading,
            start_lost: self.integrity().is_start_lost(),
        }
    }
}

/// Segment de PTS d'un PID vidéo (voir le module, R14) : repère qui ramène un PTS du flux
/// dans celui de l'index, tenu à jour à chaque publication.
///
/// Pour un PTS 33 bits `u` du segment : `anchor + wrap_diff(u, anchor_raw33)` est son instant
/// dans le repère de l'index (`anchor` est le PTS de l'index de la 1re image du segment en
/// présentation, `anchor_raw33` son PTS du flux modulo 2^33).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// Numéro du segment (croissant dans l'index du PID, y compris pour un PID qui revient).
    pub seg: u32,
    /// 1re entrée du segment en ordre de décodage.
    pub first_decode_idx: u32,
    /// Offset du 1er paquet de cette entrée.
    pub start_offset: u64,
    pub anchor_raw33: u64,
    pub anchor: i64,
    /// PTS de l'index de la 1re et de la dernière image publiées du segment (présentation).
    pub lo: i64,
    pub hi: i64,
    /// Offset du dernier paquet des images publiées du segment.
    pub last_offset: u64,
}

/// Index d'un PID vidéo : table compacte des entrées publiées (en ajout seul), détail en base.
#[derive(Debug)]
pub struct VideoIndex {
    pid: u16,
    codec: Codec,
    frames: FrameIndex,
    segments: Vec<Segment>,
    /// Octets d'ES des entrées publiées.
    es_bytes: u64,
    /// Entrées publiées dont le début est perdu.
    start_lost: u32,
    /// Voir [`VideoIndex::begun_before_pmt`].
    begun_before_pmt: bool,
    /// Positions, croissantes, des access units écartées de l'index (trop grandes, non situées) ; au
    /// plus [`MAX_SKIPPED`] : tout ce qui suit la dernière est alors tenu pour incomplet.
    skipped: Vec<u64>,
}

impl VideoIndex {
    fn new(pid: u16, codec: Codec, begun_before_pmt: bool) -> Self {
        VideoIndex {
            pid,
            codec,
            frames: FrameIndex::new(u32::from(pid), RECORD_BYTES),
            segments: Vec::new(),
            es_bytes: 0,
            start_lost: 0,
            begun_before_pmt,
            skipped: Vec::new(),
        }
    }

    #[must_use]
    pub fn pid(&self) -> u16 {
        self.pid
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Nombre d'entrées publiées : `[0, published())` est définitif.
    #[must_use]
    pub fn published(&self) -> u32 {
        self.frames.published()
    }

    #[must_use]
    pub fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.frames.entry(decode_idx)
    }

    /// Octets d'ES des entrées publiées (somme de [`AuInfo::size`] sur `[0, published())`),
    /// tenus à chaque publication : lu avec [`VideoIndex::published`] sous le même verrou
    /// ([`TsIndex::with_video`]), le débit moyen se calcule sans lire une entrée.
    #[must_use]
    pub fn es_bytes(&self) -> u64 {
        self.es_bytes
    }

    /// Entrées publiées dont le début est perdu, comptées comme [`VideoIndex::es_bytes`].
    #[must_use]
    pub fn start_lost(&self) -> u32 {
        self.start_lost
    }

    /// La vidéo a pu commencer avant la PMT qui la déclare, sans être lue, et rien ne dit cette PMT reçue
    /// aussitôt après le début du fichier (même règle que [`LostWhy::BeforePmt`]). Vrai même si aucune image
    /// n'est coupée : la PMT tombe alors entre deux images. Définitif une fois l'indexation finie.
    #[must_use]
    pub fn begun_before_pmt(&self) -> bool {
        self.begun_before_pmt
    }

    #[must_use]
    pub fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.frames.decode_idx_of(pres_idx)
    }

    /// Plus grand PTS de l'index publié (celui de la dernière image en présentation).
    #[must_use]
    pub fn last_pts(&self) -> Option<i64> {
        self.frames.last_pts()
    }

    /// Mémoire de la table compacte seule (spec M2b §10.1 : au plus 16 octets par image, même
    /// sur une entrée hostile) ; les segments sont comptés par [`VideoIndex::segment_bytes`], le
    /// détail non encore validé par [`VideoIndex::pending_bytes`].
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.frames.heap_bytes()
    }

    /// Mémoire des segments de PTS (un par discontinuité : croît avec elles, pas avec la durée).
    #[must_use]
    pub fn segment_bytes(&self) -> usize {
        self.segments.capacity() * size_of::<Segment>()
    }

    /// Mémoire du détail publié mais pas encore su validé en base (traîne) ; nulle après la
    /// fin de l'indexation.
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.frames.pending_bytes()
    }

    /// Des access units ont été écartées entre les offsets `from` et `to` compris.
    fn skipped_between(&self, from: u64, to: u64) -> bool {
        let i = self.skipped.partition_point(|&s| s < from);
        self.skipped.get(i).is_some_and(|&s| s <= to)
            || (self.skipped.len() == MAX_SKIPPED && i == MAX_SKIPPED)
    }

    /// Fusionne les segments touchés par un lot (le dernier connu peut continuer).
    fn extend_segments(&mut self, touched: &[Segment]) {
        for s in touched {
            match self.segments.last_mut() {
                Some(last) if last.seg == s.seg => {
                    last.lo = last.lo.min(s.lo);
                    last.hi = last.hi.max(s.hi);
                    last.last_offset = last.last_offset.max(s.last_offset);
                }
                _ => self.segments.push(*s),
            }
        }
    }
}

/// État partagé, sous le verrou de [`TsIndex`].
#[derive(Debug)]
struct Shared {
    structure: TsStructure,
    videos: Vec<VideoIndex>,
    progress: Progress,
    /// Pistes autres que les vidéos analysées, par PID (C18 : gardées en mémoire).
    tracks: Vec<TrackRow>,
    /// Vidéo par défaut de chaque programme : (programme, PID).
    references: Vec<(u16, u16)>,
    /// Générations publiées : structure (et vidéos par défaut), images.
    generations: IndexGenerations,
    /// Époques PCR des programmes (copie publiée de celles de l'indexeur).
    epochs: Epochs,
    /// Débit TS médian d'après les PCR (bits par seconde, [`ArrivalClock::median_rate_bps`]) ;
    /// `None` tant qu'il n'est pas connu.
    ts_rate_bps: Option<u64>,
    /// Historique des déclarations des programmes (PMT, PAT) : programme et pistes selon la
    /// position (`TsIndex::program_of_video_at`, alignement).
    declarations: Declarations,
    /// Descripteurs vidéo de chaque PID selon la position.
    descriptors: DescriptorHistory<VideoDescriptors>,
    /// À part : un descripteur de timing qui change ne fait pas changer les descripteurs vidéo.
    timing_descriptors: DescriptorHistory<TimingDescriptors>,
    /// PID du PCR de chaque vidéo selon la position ([`TsIndex::pcr_pids`]).
    pcr_pids: BTreeMap<u16, Vec<(u64, Option<u16>)>>,
    /// Pertes de paquets ([`TsIndex::losses`]).
    losses: Vec<Loss>,
}

/// Flux déclarés par une version de PMT (ou de PAT) appliquée, à partir du paquet qui la
/// complète : (PID, analysé), triés par PID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Declaration {
    offset: u64,
    streams: Vec<(u16, bool)>,
}

impl Declaration {
    fn has(&self, pid: u16) -> bool {
        self.streams.binary_search_by_key(&pid, |s| s.0).is_ok()
    }

    fn analyses(&self, pid: u16) -> bool {
        self.streams
            .binary_search_by_key(&pid, |s| s.0)
            .is_ok_and(|i| self.streams[i].1)
    }
}

/// Plafond de l'historique des déclarations ([`Declarations`]), tous programmes confondus :
/// une unité par entrée et une par flux déclaré (environ 4 Mio à la borne).
const MAX_DECLARED: usize = 1 << 20;

/// Historique des déclarations de chaque programme : une entrée à chaque changement des flux
/// déclarés (programme retiré de la PAT : entrée vide). Ne grandit qu'aux changements de PMT ou
/// de PAT ; chaque suivi coûte O(P log P + flux) pour P programmes de la structure.
///
/// Plafonds (fichier hostile, PAT et PMT changeant sans cesse) : au plus
/// [`MAX_EPOCHS_PER_PROGRAM`] entrées par programme et [`MAX_DECLARED`] unités en tout. Au-delà,
/// plus rien n'est noté pour le programme (ou pour aucun) : sa dernière entrée s'étend jusqu'à la
/// fin, comme les époques. Une piste que la PMT redéclare ensuite reste vue comme retirée (pas
/// d'unité rendue, jamais une unité d'un autre côté).
#[derive(Debug, Default)]
struct Declarations {
    programs: BTreeMap<u16, Vec<Declaration>>,
    /// Programmes de la dernière structure suivie.
    present: BTreeSet<u16>,
    /// Unités notées (entrées et flux), bornées par [`MAX_DECLARED`].
    stored: usize,
}

impl Declarations {
    /// Structure appliquée au paquet d'offset `offset`.
    fn follow(&mut self, structure: &TsStructure, offset: u64) {
        self.follow_programs(
            structure.programs.iter().map(|p| {
                (
                    p.number,
                    p.streams.iter().map(|e| (e.pid, e.analysed)).collect(),
                )
            }),
            offset,
        );
    }

    /// Programmes (numéro, flux (PID, analysé)) de la structure appliquée à `offset`.
    fn follow_programs(
        &mut self,
        programs: impl Iterator<Item = (u16, Vec<(u16, bool)>)>,
        offset: u64,
    ) {
        let mut now = BTreeSet::new();
        for (number, mut streams) in programs {
            streams.sort_unstable();
            streams.dedup_by_key(|s| s.0);
            now.insert(number);
            self.push(number, offset, streams);
        }
        let gone: Vec<u16> = self.present.difference(&now).copied().collect();
        self.present = now;
        for n in gone {
            self.push(n, offset, Vec::new());
        }
    }

    fn push(&mut self, program: u16, offset: u64, streams: Vec<(u16, bool)>) {
        let cost = 1 + streams.len();
        if self.stored + cost > MAX_DECLARED {
            return;
        }
        let list = match self.programs.entry(program) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                if streams.is_empty() {
                    return;
                }
                e.insert(Vec::new())
            }
        };
        if list.last().is_some_and(|d| d.streams == streams) || list.len() >= MAX_EPOCHS_PER_PROGRAM
        {
            return;
        }
        self.stored += cost;
        list.push(Declaration { offset, streams });
    }

    /// Déclaration du programme en vigueur à `offset` (la dernière appliquée au plus tard là).
    fn at(list: &[Declaration], offset: u64) -> Option<&Declaration> {
        let i = list.partition_point(|d| d.offset <= offset);
        list.get(i.checked_sub(1)?)
    }

    /// Voir [`TsIndex::program_of_video_at`].
    fn program_of_video_at(&self, video: u16, offset: u64) -> Option<u16> {
        if let Some((n, _)) = self
            .programs
            .iter()
            .find(|(_, list)| Self::at(list, offset).is_some_and(|d| d.analyses(video)))
        {
            return Some(*n);
        }
        self.programs
            .iter()
            .filter_map(|(n, list)| Some((list.iter().find(|d| d.analyses(video))?.offset, *n)))
            .min_by_key(|x| x.0)
            .map(|x| x.1)
    }

    /// La piste `pid` du programme est retirée à `offset` : une déclaration antérieure ou en
    /// vigueur l'a portée, celle en vigueur ne la porte plus. Une piste pas encore déclarée (à
    /// venir) ne l'est pas : elle n'a aucune unité avant sa déclaration.
    fn retired(&self, program: u16, pid: u16, offset: u64) -> bool {
        let Some(list) = self.programs.get(&program) else {
            return false;
        };
        let i = list.partition_point(|d| d.offset <= offset);
        match i.checked_sub(1) {
            None => false,
            Some(k) => !list[k].has(pid) && list[..k].iter().any(|d| d.has(pid)),
        }
    }
}

/// Positions d'access units écartées gardées par vidéo (512 Kio).
const MAX_SKIPPED: usize = 1 << 16;

/// Changements de descripteurs gardés au plus par historique, tous PID confondus (quelques Mio).
const MAX_DESCRIPTOR_CHANGES: usize = 1 << 16;

/// Descripteurs (vidéo, ou de timing) de chaque PID analysé, selon la position : une entrée par changement, à
/// partir du paquet qui complète la PMT ; `None` : le PID n'est plus déclaré.
///
/// Au-delà de [`MAX_DESCRIPTOR_CHANGES`] (PMT qui change sans cesse), plus rien n'est noté : les
/// descripteurs sont alors inconnus à partir du 1er changement non noté.
#[derive(Debug, Default)]
struct DescriptorHistory<D> {
    by_pid: BTreeMap<u16, Vec<(u64, Option<D>)>>,
    stored: usize,
    /// Position du 1er changement non noté.
    unknown_from: Option<u64>,
}

impl<D: Copy + PartialEq> DescriptorHistory<D> {
    /// Structure appliquée au paquet d'offset `offset` ; `of` : descripteurs suivis.
    fn follow(&mut self, structure: &TsStructure, offset: u64, of: impl Fn(&EsInfo) -> D) {
        let mut now = BTreeMap::new();
        for s in structure.programs.iter().flat_map(|p| &p.streams) {
            if s.analysed {
                now.entry(s.pid).or_insert_with(|| of(s));
            }
        }
        self.apply(&now, offset);
    }

    fn apply(&mut self, now: &BTreeMap<u16, D>, offset: u64) {
        let known: Vec<u16> = self.by_pid.keys().copied().collect();
        for pid in known {
            if !now.contains_key(&pid) {
                self.push(pid, offset, None);
            }
        }
        for (pid, d) in now {
            self.push(*pid, offset, Some(*d));
        }
    }

    fn push(&mut self, pid: u16, offset: u64, d: Option<D>) {
        let list = self.by_pid.entry(pid).or_default();
        if list.last().is_some_and(|l| l.1 == d) {
            return;
        }
        if self.stored >= MAX_DESCRIPTOR_CHANGES {
            self.unknown_from.get_or_insert(offset);
            return;
        }
        self.stored += 1;
        list.push((offset, d));
    }

    /// États en vigueur de `from` à `to` compris (celui de la 1re déclaration avant elle).
    fn between(&self, pid: u16, from: u64, to: u64) -> impl Iterator<Item = Option<D>> + '_ {
        let list = self.by_pid.get(&pid).map_or(&[][..], Vec::as_slice);
        let end = list.partition_point(|d| d.0 <= to).max(1).min(list.len());
        let start = list[..end].partition_point(|d| d.0 <= from);
        list[start.saturating_sub(1)..end].iter().map(|d| d.1)
    }

    /// Voir [`TsIndex::video_descriptors_between`].
    fn only(&self, pid: u16, from: u64, to: u64) -> Option<D> {
        if self.unknown_from.is_some_and(|u| u <= to) {
            return None;
        }
        let mut states = self.between(pid, from, to).flatten();
        let first = states.next()?;
        states.all(|d| d == first).then_some(first)
    }

    /// Voir [`TsIndex::video_dropped_between`].
    fn dropped(&self, pid: u16, from: u64, to: u64) -> bool {
        self.unknown_from.is_some_and(|u| u <= to)
            || self.between(pid, from, to).any(|d| d.is_none())
    }
}

/// Générations de l'index : chacune avance quand la partie qu'elle désigne est republiée.
/// Deux relevés égaux garantissent que ni la structure, ni les vidéos par défaut, ni le nombre
/// d'images publiées d'aucune vidéo n'ont changé entre eux.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexGenerations {
    /// Structure (PAT, PMT) et vidéos par défaut des programmes.
    pub structure: u64,
    /// Images publiées, toutes vidéos confondues.
    pub frames: u64,
}

/// Marques de l'index ([`TsIndex::marks_since`]), relevées sous un seul verrou.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexMarks {
    pub generations: IndexGenerations,
    /// Vidéo par défaut de chaque programme (programme, PID), si la génération de structure a
    /// changé depuis le relevé connu ; sinon `None`.
    pub references: Option<Vec<(u16, u16)>>,
    /// Images publiées de chaque vidéo indexée (PID, nombre).
    pub published: Vec<(u16, u32)>,
}

/// Index d'un fichier, lisible pendant son indexation (verrou lecteurs/écrivain interne,
/// tenu brièvement par l'indexeur à chaque publication), et sa base de travail.
#[derive(Debug)]
pub struct TsIndex {
    format: PacketFormat,
    store: Arc<Store>,
    inner: RwLock<Shared>,
    /// Jeton de la base posé par `TsFile` (voir `crate::file`).
    guard: WeakGuard,
    /// Dernier résultat de [`TsIndex::frame_at`] par vidéo (hors du verrou de l'index).
    cursors: Mutex<Vec<FrameCursor>>,
    /// Lectures en base faites par [`TsIndex::frame_at`] (diagnostic du coût).
    frame_reads: AtomicU64,
    /// Segments des pistes lus en base pour l'alignement, gardés par publication.
    pub(crate) facts_cache: ma_align::FactsCache,
    /// Passe d'indexation terminée, quelle qu'en soit l'issue ([`TsIndex::pass_ended`]).
    ended: AtomicBool,
    /// Passe d'indexation annulée ([`TsIndex::pass_cancelled`]).
    cancelled: AtomicBool,
    /// Discontinuités déclarées de l'indexation (posées à son départ) : la relecture d'une entrée
    /// les franchit comme elle.
    disc: OnceLock<Arc<Discontinuities>>,
    /// Réveil des attentes ([`TsIndex::wait_pass_end`], `TsFile::wait_first_frame`), notifié
    /// après chaque publication de l'index (verrou de l'index relâché) et à la fin de la passe.
    changed: Signal,
}

/// Curseur de [`TsIndex::frame_at`] : l'image `k` de la vidéo `pid` est l'image courante de
/// toute position de `[start, next)` (C12 : aucune lecture pour une position qui y tombe). Une
/// entrée publiée ne change plus : le curseur reste juste ; `next = None` : `k` est la dernière
/// image d'un index tout publié.
#[derive(Debug, Clone, Copy)]
struct FrameCursor {
    pid: u16,
    k: u32,
    start: u64,
    next: Option<u64>,
}

/// Détail illisible relu de la base (ligne d'une autre taille ou code inconnu).
fn bad_row(len: usize) -> StoreError {
    StoreError::BadRowLength {
        len,
        row_len: RECORD_BYTES,
    }
}

impl TsIndex {
    /// Index vide d'un fichier de `bytes_total` octets, écrit dans `store`.
    #[must_use]
    pub fn new(format: PacketFormat, bytes_total: u64, store: Arc<Store>) -> TsIndex {
        TsIndex {
            format,
            store,
            guard: Mutex::new(Weak::new()),
            cursors: Mutex::new(Vec::new()),
            frame_reads: AtomicU64::new(0),
            facts_cache: ma_align::FactsCache::default(),
            ended: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            disc: OnceLock::new(),
            changed: Signal::new(),
            inner: RwLock::new(Shared {
                structure: TsStructure {
                    format,
                    ts_id: None,
                    has_cat: false,
                    programs: Vec::new(),
                },
                videos: Vec::new(),
                progress: Progress {
                    bytes_done: 0,
                    bytes_total,
                    complete: false,
                },
                tracks: Vec::new(),
                references: Vec::new(),
                generations: IndexGenerations::default(),
                epochs: Epochs::default(),
                ts_rate_bps: None,
                declarations: Declarations::default(),
                descriptors: DescriptorHistory::default(),
                timing_descriptors: DescriptorHistory::default(),
                pcr_pids: BTreeMap::new(),
                losses: Vec::new(),
            }),
        }
    }

    fn read(&self) -> RwLockReadGuard<'_, Shared> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Shared> {
        self.inner.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_guard(&self, guard: &Arc<BaseGuard>) {
        *self.guard.lock().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(guard);
    }

    /// Jeton de la base, tant que le fichier ou une de ses sources le garde.
    pub(crate) fn guard(&self) -> Option<Arc<BaseGuard>> {
        self.guard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade()
    }

    /// Octets d'ES de l'entrée `au` du PID `pid`, relus dans `reader` ([`crate::read_es`]),
    /// exactement ceux de l'indexation, discontinuités déclarées comprises.
    ///
    /// # Errors
    /// Celles de [`crate::read_es`].
    pub fn read_es(
        &self,
        reader: &dyn ReadAt,
        pid: u16,
        au: &AuInfo,
        buf: &mut Vec<u8>,
    ) -> Result<(), IoError> {
        let disc = self.disc.get().map(|d| &**d);
        read_es_across(reader, self.format, disc, pid, (au.start, au.end), buf)
    }

    /// Relit l'entrée `au` du PID `pid` dans `buf` (comme [`TsIndex::read_es`]) et remplit sa carte
    /// `map` : paquet de chaque octet (numéros comptés depuis `au.packet_index`) et, pour une
    /// entrée endommagée, 1er paquet reçu après la perte.
    ///
    /// # Errors
    /// Celles de [`crate::read_es`].
    pub fn read_entry(
        &self,
        reader: &dyn ReadAt,
        pid: u16,
        au: &AuInfo,
        buf: &mut Vec<u8>,
        map: &mut EsMap,
    ) -> Result<(), IoError> {
        let disc = self.disc.get().map(|d| &**d);
        read_entry(reader, self.format, disc, pid, au, buf, map)
    }

    /// Base de travail de l'index (détail, PCR, messages).
    #[must_use]
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Dernière structure vue (PAT, PMT, SDT).
    #[must_use]
    pub fn structure(&self) -> TsStructure {
        self.read().structure.clone()
    }

    /// Descripteurs vidéo du PID `pid` dans la dernière PMT ; vides s'il n'y est pas.
    #[must_use]
    pub fn video_descriptors(&self, pid: u16) -> VideoDescriptors {
        self.read()
            .structure
            .programs
            .iter()
            .flat_map(|p| &p.streams)
            .find(|s| s.pid == pid)
            .map(|s| s.video)
            .unwrap_or_default()
    }

    /// Descripteurs vidéo que la PMT donne au PID `pid` de l'offset `from` à l'offset `to` compris ;
    /// vides si elle n'en porte aucun. `None` : ils y changent, ou sont inconnus ; aucun ne vaut
    /// alors pour toute la plage.
    #[must_use]
    pub fn video_descriptors_between(
        &self,
        pid: u16,
        from: u64,
        to: u64,
    ) -> Option<VideoDescriptors> {
        self.read().descriptors.only(pid, from, to)
    }

    /// Descripteurs de timing (STD, HRD) que la PMT donne au PID `pid` entre les offsets `from` et
    /// `to` compris, dans les conditions de [`TsIndex::video_descriptors_between`].
    #[must_use]
    pub fn timing_descriptors_between(
        &self,
        pid: u16,
        from: u64,
        to: u64,
    ) -> Option<TimingDescriptors> {
        self.read().timing_descriptors.only(pid, from, to)
    }

    /// Des images de la vidéo `pid` manquent peut-être à l'index entre les offsets `from` et `to`
    /// compris : la PMT a cessé de la déclarer, ou des access units ont été écartées (trop grandes,
    /// non situées). Vrai aussi si rien ne dit le contraire.
    #[must_use]
    pub fn video_dropped_between(&self, pid: u16, from: u64, to: u64) -> bool {
        let sh = self.read();
        sh.descriptors.dropped(pid, from, to)
            || sh
                .videos
                .iter()
                .any(|v| v.pid == pid && v.skipped_between(from, to))
    }

    /// PID vidéo indexés, dans l'ordre de leur apparition (y compris ceux retirés depuis).
    #[must_use]
    pub fn videos(&self) -> Vec<(u16, Codec)> {
        self.read()
            .videos
            .iter()
            .map(|v| (v.pid, v.codec))
            .collect()
    }

    /// Applique `f` à l'index du PID `pid`, sous le verrou de lecture (sans copie). `f` ne doit
    /// pas rappeler `TsIndex` (verrou non réentrant).
    pub fn with_video<R>(&self, pid: u16, f: impl FnOnce(&VideoIndex) -> R) -> Option<R> {
        self.read().videos.iter().find(|v| v.pid == pid).map(f)
    }

    /// Positions, horodatages et drapeaux de l'entrée `decode_idx` (publiée) du PID `pid` : de la
    /// traîne en mémoire tant que la base ne l'a pas validée, sinon de la base, lue **hors** du
    /// verrou (la navigation n'attend jamais l'écrivain). `None` si l'entrée n'est pas publiée.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite` (lecture en base) ; `BadRowLength` pour une ligne illisible.
    pub fn au(&self, pid: u16, decode_idx: u32) -> Result<Option<AuInfo>, StoreError> {
        self.au_on(ReadLane::Nav, pid, decode_idx)
    }

    /// Comme [`TsIndex::au`] (voie de la navigation), la base étant lue sur la voie `lane` : le
    /// contrôle de syntaxe lit par [`ReadLane::Analysis`].
    ///
    /// # Errors
    /// Celles de [`TsIndex::au`].
    pub fn au_on(
        &self,
        lane: ReadLane,
        pid: u16,
        decode_idx: u32,
    ) -> Result<Option<AuInfo>, StoreError> {
        let detail = self.with_video(pid, |v| v.frames.detail(decode_idx));
        let row = match detail {
            None | Some(Detail::Absent) => return Ok(None),
            Some(Detail::Tail(row)) => row,
            // Validé selon l'écrivain : son absence est un invariant rompu, jamais « non publié ».
            Some(Detail::Stored) => self
                .store
                .frame_row_on(lane, u32::from(pid), decode_idx)?
                .ok_or(StoreError::MissingFrameRow {
                    track: u32::from(pid),
                    idx: decode_idx,
                })?,
        };
        Record::from_bytes(&row)
            .map(|r| Some(r.au()))
            .ok_or_else(|| bad_row(row.len()))
    }

    /// Entrées publiées `range` du PID `pid`, dans l'ordre, lues d'un bloc sur la voie `lane` ; moins
    /// que demandé à la fin de l'index.
    ///
    /// # Errors
    /// Celles de [`TsIndex::au`].
    pub fn aus_on(
        &self,
        lane: ReadLane,
        pid: u16,
        range: std::ops::Range<u32>,
    ) -> Result<Vec<AuInfo>, StoreError> {
        let end = self
            .with_video(pid, VideoIndex::published)
            .unwrap_or(0)
            .min(range.end);
        let range = range.start.min(end)..end;
        let rows = self
            .store
            .frame_rows_on(lane, u32::from(pid), range.clone())?;
        let mut out = Vec::with_capacity(range.len());
        for row in &rows {
            out.push(
                Record::from_bytes(row)
                    .map(|r| r.au())
                    .ok_or_else(|| bad_row(row.len()))?,
            );
        }
        // Fin pas encore validée en base : lue une à une, dans la traîne.
        let stored = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        for i in range.start.saturating_add(stored)..range.end {
            out.extend(self.au_on(lane, pid, i)?);
        }
        Ok(out)
    }

    /// PID du PCR du programme de la vidéo `pid` : offset du paquet à partir duquel il vaut, dans
    /// l'ordre du fichier ; `None` : le programme n'en a pas. Retirée de la PMT, la vidéo garde le
    /// dernier. Au plus [`MAX_PCR_PIDS`] entrées : à la dernière, `None`, l'index ne le suit plus.
    #[must_use]
    pub fn pcr_pids(&self, pid: u16) -> Vec<(u64, Option<u16>)> {
        self.read().pcr_pids.get(&pid).cloned().unwrap_or_default()
    }

    /// Pertes de paquets, sur tous les PID, dans l'ordre du fichier. Au-delà de 65 536, plus aucune
    /// n'est notée.
    #[must_use]
    pub fn losses(&self) -> Vec<Loss> {
        self.read().losses.clone()
    }

    /// Segments de PTS publiés du PID vidéo `pid`, dans l'ordre (vide pour un autre PID).
    #[must_use]
    pub fn segments(&self, pid: u16) -> Vec<Segment> {
        self.with_video(pid, |v| v.segments.clone())
            .unwrap_or_default()
    }

    /// Époques PCR du programme `program` publiées, dans l'ordre du fichier (la dernière reste
    /// ouverte pendant l'indexation).
    #[must_use]
    pub fn epochs(&self, program: u16) -> Vec<Epoch> {
        self.read().epochs.of_program(program).to_vec()
    }

    /// Positions des ruptures de PCR du programme `program` : début de chaque époque publiée
    /// après la 1re, dans l'ordre du fichier.
    pub(crate) fn pcr_breaks(&self, program: u16) -> Vec<u64> {
        let sh = self.read();
        let epochs = sh.epochs.of_program(program);
        epochs.iter().skip(1).map(|e| e.first_offset).collect()
    }

    #[must_use]
    pub fn progress(&self) -> Progress {
        self.read().progress
    }

    /// Débit TS médian publié d'après les PCR (bits par seconde, [`ArrivalClock`]) ; `None`
    /// tant que le PID de PCR suivi n'a pas deux intervalles valides.
    #[must_use]
    pub fn ts_rate_bps(&self) -> Option<u64> {
        self.read().ts_rate_bps
    }

    /// Vrai une fois la passe d'indexation terminée, quelle qu'en soit l'issue : allée au bout,
    /// annulée, en échec (lecture, base, contrôle de fin), fil qui panique ou qui n'a pas pu
    /// démarrer. Posé **après** `progress().complete` : lu vrai, `complete` est définitif, et
    /// faux signifie que l'index ne sera jamais complet.
    #[must_use]
    pub fn pass_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Vrai si la passe d'indexation s'est terminée sur une annulation (`IndexError::Cancelled`).
    /// Posé **avant** [`TsIndex::pass_ended`] : une passe vue terminée et non annulée a échoué
    /// ou est allée au bout.
    #[must_use]
    pub fn pass_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Attend la fin de la passe d'indexation (allée au bout, annulée ou en échec) au plus
    /// `timeout`, sans sondage : l'indexeur notifie la fin de passe. Vrai si la passe est finie.
    #[must_use]
    pub fn wait_pass_end(&self, timeout: Duration) -> bool {
        self.changed.wait_while(timeout, || !self.pass_ended())
    }

    /// Attend, au plus `timeout`, que `pending` devienne faux ; `pending` est réévalué à chaque
    /// publication de l'index et à la fin de la passe (sans sondage). Vrai si `pending` est
    /// faux au retour. `pending` ne doit pas attendre l'indexeur.
    pub(crate) fn wait_change(&self, timeout: Duration, pending: impl FnMut() -> bool) -> bool {
        self.changed.wait_while(timeout, pending)
    }

    fn end_pass(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.changed.notify();
    }

    /// Pistes du fichier autres que les vidéos analysées (une par PID, 1er programme qui le
    /// déclare), par PID croissant ; lues en mémoire (C18), donc complètes dès que la PMT est
    /// vue, avant toute validation en base. L'unité d'une piste de données n'est connue qu'à son
    /// 1er PUSI (`Pes` jusque-là). Elles sont aussi écrites en base (`Store::tracks`).
    ///
    /// # Errors
    /// Aucune aujourd'hui (lecture en mémoire) ; le type garde la place d'une lecture en base.
    pub fn tracks(&self) -> Result<Vec<TrackRow>, StoreError> {
        Ok(self.read().tracks.clone())
    }

    /// Vidéo par défaut du programme `program` : sa 1re vidéo analysée et indexée, dans
    /// l'ordre de la PMT ; `None` pour un programme sans vidéo (PTS brut seul) ou inconnu.
    #[must_use]
    pub fn reference_video(&self, program: u16) -> Option<u16> {
        self.read()
            .references
            .iter()
            .find(|r| r.0 == program)
            .map(|r| r.1)
    }

    /// Programme de la vidéo `video` : le 1er programme de la structure dont la PMT la déclare
    /// et qui l'analyse ; `None` pour un PID qui n'est pas une vidéo indexée.
    #[must_use]
    pub fn program_of_video(&self, video: u16) -> Option<u16> {
        let sh = self.read();
        if sh.videos.iter().all(|v| v.pid != video) {
            return None;
        }
        sh.structure
            .programs
            .iter()
            .find(|p| p.streams.iter().any(|e| e.pid == video && e.analysed))
            .map(|p| p.number)
    }

    /// Programme qui déclare (et analyse) `video` d'après la PMT en vigueur à `offset` ;
    /// à défaut (image antérieure à la 1re PMT qui la déclare), la 1re déclaration qui la déclare.
    #[must_use]
    pub fn program_of_video_at(&self, video: u16, offset: u64) -> Option<u16> {
        let sh = self.read();
        if sh.videos.iter().all(|v| v.pid != video) {
            return None;
        }
        sh.declarations.program_of_video_at(video, offset)
    }

    /// Programme de la vidéo `video` à `offset` (voir [`TsIndex::program_of_video_at`]) et les
    /// PID de pistes que ce programme ne déclarait plus à cet offset (retirés), sous un seul
    /// verrou : l'alignement ne retient que les pistes déclarées à la position de l'image, et
    /// celles qui ne le sont pas encore.
    pub(crate) fn program_at(
        &self,
        video: u16,
        offset: u64,
        tracks: &[u16],
    ) -> Option<(u16, Vec<u16>)> {
        let sh = self.read();
        if sh.videos.iter().all(|v| v.pid != video) {
            return None;
        }
        let program = sh.declarations.program_of_video_at(video, offset)?;
        let retired = tracks
            .iter()
            .copied()
            .filter(|&pid| sh.declarations.retired(program, pid, offset))
            .collect();
        Some((program, retired))
    }

    /// Dernière structure vue et sa génération (`IndexGenerations::structure`), lues sous le
    /// même verrou : une génération inchangée garantit la même structure.
    #[must_use]
    pub fn structure_marked(&self) -> (TsStructure, u64) {
        let sh = self.read();
        (sh.structure.clone(), sh.generations.structure)
    }

    /// Marques de l'index sous un seul verrou de lecture, si elles ont changé depuis `known` :
    /// `None` si les générations sont celles de `known` (O(1)) ; sinon les images publiées de
    /// chaque vidéo, et les vidéos par défaut si la structure a changé.
    #[must_use]
    pub fn marks_since(&self, known: Option<IndexGenerations>) -> Option<IndexMarks> {
        let sh = self.read();
        if known == Some(sh.generations) {
            return None;
        }
        let structure_changed = known.is_none_or(|k| k.structure != sh.generations.structure);
        Some(IndexMarks {
            generations: sh.generations,
            references: structure_changed.then(|| sh.references.clone()),
            published: sh.videos.iter().map(|v| (v.pid, v.published())).collect(),
        })
    }

    /// Lectures en base faites par [`TsIndex::frame_at`] depuis la création de l'index.
    #[must_use]
    pub fn frame_reads(&self) -> u64 {
        self.frame_reads.load(Ordering::Relaxed)
    }

    /// Image courante de la position `offset` (octet 0x47 d'un paquet) dans le programme
    /// `program` : la dernière image de sa vidéo par défaut dont `start.packet_offset` ≤
    /// `offset` (deux AU qui commencent dans le même paquet : la dernière des deux).
    ///
    /// - `Pending` tant que ce n'est pas décidable : aucune image publiée ne commence après
    ///   `offset` et `all_published` est faux, ou vidéo du programme encore inconnue (C11 : PMT
    ///   pas encore vue) et `all_published` faux.
    /// - `NoVideo` : programme sans vidéo par défaut alors que sa PMT est connue (ou
    ///   `all_published`) ; `BeforeFirst` : `offset` précède la 1re image.
    ///
    /// Un curseur par vidéo (dernier résultat et début de l'image suivante) sert le cas croissant
    /// sans lecture ; sinon, recherche dichotomique sur `start.packet_offset` (le début des images
    /// croît avec `decode_idx`). Le détail validé est lu sur la voie `lane` de la base, jamais
    /// sur celle de la navigation (C12) : [`ReadLane::Analysis`] pour les observateurs TR,
    /// [`ReadLane::Query`] pour l'écran.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite` (lecture en base) ; `BadRowLength`, `MissingFrameRow` pour un détail
    /// illisible ou absent.
    pub fn frame_at(
        &self,
        lane: ReadLane,
        program: u16,
        offset: u64,
        all_published: bool,
    ) -> Result<FrameLookup, StoreError> {
        let pid = {
            let sh = self.read();
            let Some(pid) = sh.references.iter().find(|r| r.0 == program).map(|r| r.1) else {
                // PMT vue (flux déclarés ou PCR_PID : une PMT non vue n'a ni l'un ni l'autre) et
                // sans flux vidéo analysé : définitif. Une vidéo déclarée mais pas (encore)
                // référencée reste `Pending` (C11).
                let no_video = sh.structure.programs.iter().any(|p| {
                    p.number == program
                        && (p.pcr_pid.is_some() || !p.streams.is_empty())
                        && !p.streams.iter().any(|e| e.analysed)
                });
                return Ok(if all_published || no_video {
                    FrameLookup::NoVideo
                } else {
                    FrameLookup::Pending
                });
            };
            pid
        };
        self.frame_of(lane, pid, offset, all_published)
    }

    /// [`TsIndex::frame_at`] dans les images de la vidéo `pid`, quel que soit son programme.
    /// `NoVideo` : pas une vidéo indexée.
    ///
    /// # Errors
    /// Celles de [`TsIndex::frame_at`].
    pub fn frame_of(
        &self,
        lane: ReadLane,
        pid: u16,
        offset: u64,
        all_published: bool,
    ) -> Result<FrameLookup, StoreError> {
        let Some(published) = self.with_video(pid, VideoIndex::published) else {
            return Ok(FrameLookup::NoVideo);
        };
        if published == 0 {
            return Ok(if all_published {
                FrameLookup::BeforeFirst
            } else {
                FrameLookup::Pending
            });
        }
        let cursor = self
            .cursors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|c| c.pid == pid)
            .copied()
            .filter(|c| c.k < published);
        // Bornes connues : `lo` = (rang, début) d'une image qui commence à `offset` ou avant ;
        // `[first, end)` = rangs à examiner ; `end_start` = début de l'image `end` (> `offset`).
        let mut lo: Option<(u32, u64)> = None;
        let mut end = published;
        let mut end_start = None;
        if let Some(c) = cursor {
            if offset >= c.start {
                match c.next {
                    Some(next) if offset < next => return Ok(FrameLookup::Frame(c.k)),
                    None if all_published && c.k + 1 == published => {
                        return Ok(FrameLookup::Frame(c.k));
                    }
                    Some(next) => lo = Some((c.k + 1, next)),
                    None => lo = Some((c.k, c.start)),
                }
            } else {
                end = c.k;
                end_start = Some(c.start);
            }
        }
        let mut first = lo.map_or(0, |l| l.0 + 1);
        // Cas croissant : l'image qui suit `lo` d'abord (une lecture), puis la dichotomie.
        let mut next_first = lo.is_some();
        while first < end {
            let mid = if next_first {
                first
            } else {
                first + (end - first) / 2
            };
            next_first = false;
            let at = self.start_offset(lane, pid, mid)?;
            if at <= offset {
                lo = Some((mid, at));
                first = mid + 1;
            } else {
                end = mid;
                end_start = Some(at);
            }
        }
        let Some((frame, start)) = lo else {
            return Ok(FrameLookup::BeforeFirst);
        };
        let next = if end < published { end_start } else { None };
        if next.is_none() && !all_published {
            return Ok(FrameLookup::Pending);
        }
        let mut cursors = self.cursors.lock().unwrap_or_else(PoisonError::into_inner);
        let cursor = FrameCursor {
            pid,
            k: frame,
            start,
            next,
        };
        match cursors.iter_mut().find(|c| c.pid == pid) {
            Some(slot) => *slot = cursor,
            None => cursors.push(cursor),
        }
        Ok(FrameLookup::Frame(frame))
    }

    /// Positions que [`TsIndex::frame_of`] situe dans l'image `decode_idx` de la vidéo `pid` :
    /// `[début, fin)`, `fin` étant le début de l'image suivante, `None` (sans borne) pour la
    /// dernière image quand `all_published` (elle contient tout ce qui la suit). Intervalle vide
    /// (`début == fin`) pour une image qui commence dans le même paquet que la suivante (la
    /// position va à la dernière des deux). `None` : pas une vidéo indexée, image pas publiée, ou
    /// dernière image publiée tant que `all_published` est faux (sa fin n'est pas décidée :
    /// `frame_of` y répond `Pending`).
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`, `BadRowLength`,
    /// `MissingFrameRow`).
    pub fn frame_span(
        &self,
        lane: ReadLane,
        pid: u16,
        decode_idx: u32,
        all_published: bool,
    ) -> Result<Option<(u64, Option<u64>)>, StoreError> {
        let published = self.with_video(pid, VideoIndex::published).unwrap_or(0);
        if decode_idx >= published {
            return Ok(None);
        }
        let end = if decode_idx + 1 < published {
            Some(self.start_offset(lane, pid, decode_idx + 1)?)
        } else if all_published {
            None
        } else {
            return Ok(None);
        };
        Ok(Some((self.start_offset(lane, pid, decode_idx)?, end)))
    }

    /// `start.packet_offset` de l'image publiée `decode_idx` de `pid` : de la traîne, sinon de la
    /// base par la voie `lane`.
    fn start_offset(&self, lane: ReadLane, pid: u16, decode_idx: u32) -> Result<u64, StoreError> {
        let missing = StoreError::MissingFrameRow {
            track: u32::from(pid),
            idx: decode_idx,
        };
        let row = match self.with_video(pid, |v| v.frames.detail(decode_idx)) {
            None | Some(Detail::Absent) => return Err(missing),
            Some(Detail::Tail(row)) => row,
            Some(Detail::Stored) => {
                self.frame_reads.fetch_add(1, Ordering::Relaxed);
                self.store
                    .frame_row_on(lane, u32::from(pid), decode_idx)?
                    .ok_or(missing)?
            }
        };
        Record::from_bytes(&row)
            .map(|r| r.au().start.packet_offset)
            .ok_or_else(|| bad_row(row.len()))
    }

    #[must_use]
    pub fn format(&self) -> PacketFormat {
        self.format
    }
}

#[cfg(any(test, feature = "testutil"))]
impl TsIndex {
    /// Tests : index sur une base neuve d'un espace de travail temporaire (gardé vivant par la
    /// base, supprimé avec elle).
    ///
    /// # Panics
    /// Si l'espace de travail temporaire ou la base ne peuvent être créés.
    #[must_use]
    pub fn for_test(format: PacketFormat, bytes_total: u64) -> TsIndex {
        let workspace =
            Arc::new(ma_store::Workspace::temporary().expect("espace de travail temporaire"));
        let store = workspace
            .create_store(ma_store::StoreOptions::default())
            .expect("base de travail");
        TsIndex::new(format, bytes_total, store)
    }
}

/// Réglages de l'indexation.
#[derive(Debug, Clone)]
pub struct IndexOptions {
    /// Taille des lectures, et intervalle (en octets) entre deux consultations de l'annulation
    /// et de l'horloge de publication. Les lectures sont bornées à [16 Kio, 4 Mio].
    pub chunk_size: usize,
    /// Intervalle entre deux publications (zéro : à chaque bloc).
    pub publish_every: Duration,
    /// Lecture de la syntaxe vidéo. Défaut : `SyntaxLevel::IndexOnly`, sans faute rendue, comme
    /// le registre de `ma-open` ; `Full` rend les fautes en messages de famille `Syntax`. Les
    /// jeux de paramètres sont écrits en base dans les deux cas.
    pub syntax: SyntaxLevel,
    /// Discontinuités déclarées hors bande (ressource segmentée : `EXT-X-DISCONTINUITY`,
    /// segment perdu), partagées avec la source qui les complète et avec l'analyse TR 101 290 :
    /// le premier paquet d'offset ≥ chacune est lu comme si chaque PID y portait un
    /// `discontinuity_indicator` (voir le module `epochs`). Défaut : liste vide.
    pub discontinuities: Arc<Discontinuities>,
    /// Limites qui touchent un segment reconstitué (offsets triés ; HLS.RECON.06) : un
    /// `ts-cc-gap` levé au 1er paquet de chaque PID qui suit l'une d'elles, ou un
    /// `ts-pts-discontinuity` au 1er RAP daté de chaque piste qui la suit, porte
    /// `reconstructed` (et une erreur y deviendrait un avertissement), comme l'image perdue ou au
    /// début perdu à cette limite. Seuls les messages la
    /// lisent : ni les époques ni les segments de piste (une limite reconstituée n'est pas une
    /// discontinuité déclarée). Limite connue : une piste sans RAP daté dans le segment qui suit
    /// la limite garde la marque jusqu'à son prochain RAP daté, si bien qu'un saut de PTS à la
    /// limite listé → listé suivante est lui aussi marqué. Défaut : vide.
    pub soft_boundaries: Arc<[u64]>,
    /// Jeton d'annulation fourni par l'appelant, pris par la passe lancée en fond
    /// ([`spawn_index_observed`], `TsFile`) à la place d'un jeton neuf : un observateur qui le
    /// tient peut arrêter la passe dès son premier point de contrôle (borne de l'espace de
    /// travail, `ma-open`). Défaut : `None` (jeton neuf). Sans effet sur [`index`], qui reçoit le
    /// sien.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for IndexOptions {
    fn default() -> Self {
        IndexOptions {
            chunk_size: 4 << 20,
            publish_every: Duration::from_millis(100),
            syntax: SyntaxLevel::default(),
            discontinuities: Discontinuities::empty(),
            soft_boundaries: Arc::from([]),
            cancel: None,
        }
    }
}

/// Fin anticipée de l'indexation ; l'index partiel publié reste valable.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("indexation annulée")]
    Cancelled,
    /// La base de travail a refusé une écriture (supprimée, écrivain arrêté) : l'index publié
    /// reste lisible tant que la base existe.
    #[error(transparent)]
    Store(#[from] StoreError),
}

// ------------------------------------------------------------------ entrées d'un PID

/// AU résolue : positions dans le fichier, horodatages bruts et métadonnées.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResolvedAu {
    pub(crate) es_start: u64,
    pub(crate) es_end: u64,
    pub(crate) start: EsPos,
    pub(crate) end: EsPos,
    pub(crate) packet_index: u64,
    /// Numéro du paquet qui porte le dernier octet.
    pub(crate) last_packet: u64,
    pub(crate) pes_packet: u64,
    pub(crate) pts: Option<u64>,
    pub(crate) dts: Option<u64>,
    pub(crate) stamps: StampFlags,
    /// Voir [`AuInfo::random_access`].
    pub(crate) random_access: Option<bool>,
    /// Octets perdus dans l'AU (`damaged`) : numéro du 1er paquet reçu sur le PID après son
    /// 1er trou.
    pub(crate) loss: Option<u64>,
    /// Aucun début de tranche lu, à cause d'une perte.
    pub(crate) start_lost: Option<LostWhy>,
    /// Paquets perdus dans l'AU, au moins ; `None` : inconnu.
    pub(crate) lost_packets: Option<u8>,
    /// Dernière perte dans l'AU ou à sa fin, paquets embrouillés exceptés.
    pub(crate) hole: Option<Hole>,
    /// Des paquets embrouillés dans l'AU ou à sa fin : il peut y avoir des images qu'on n'a pas lues.
    pub(crate) unreadable: bool,
    /// Champ dont l'autre est perdu : il fait l'image à lui seul.
    pub(crate) alone: bool,
    /// Champ `alone` dont l'autre est coupé par le début de la vidéo, et pourquoi : rien n'est perdu entre eux.
    pub(crate) first_cut: Option<LostWhy>,
    pub(crate) meta: AuMeta,
}

impl ResolvedAu {
    /// Arrête l'AU à sa dernière perte : ce qui la suit est à une autre image.
    pub(crate) fn cut(&mut self) {
        let Some(h) = self.hole else {
            return;
        };
        self.es_end = h.at.max(self.es_start);
        (self.end, self.last_packet) = (h.end, h.last_packet);
        if !h.start_read {
            // La tranche lue était celle de l'autre image.
            self.start_lost = self.start_lost.or(Some(LostWhy::SliceStart));
        }
    }

    /// 2e champ dont le 1er est perdu : il fait l'image à lui seul, abîmée.
    pub(crate) fn lose_first_field(&mut self) {
        self.keep_alone();
        self.loss = self.loss.or(Some(self.packet_index));
    }

    /// 2e champ dont le 1er n'est pas lu. Un 2e champ P suit aussi bien un I qu'un P.
    pub(crate) fn keep_alone(&mut self) {
        self.alone = true;
        if self.meta.picture == PictureType::P {
            self.meta.picture = PictureType::Unknown;
        }
    }

    /// Début perdu : ni type, ni point d'accès, ni champ, au lieu des défauts du découpeur ; l'image
    /// peut servir de référence. Sinon, l'AU telle quelle.
    fn without_guesses(mut self) -> Self {
        if self.start_lost.is_some() {
            self.meta = AuMeta {
                picture: PictureType::Unknown,
                reference: true,
                params: self.meta.params,
                captions: self.meta.captions,
                ends: self.meta.ends,
                ..AuMeta::default()
            };
        }
        self
    }

    /// Intégrité de l'entrée dont l'AU est la 1re ; `damaged` : des octets manquent à l'entrée.
    fn integrity(&self, damaged: bool) -> Integrity {
        let start = |why, packets| {
            Integrity::StartLost(LostStart {
                why,
                count: LostCount::One,
                packets,
            })
        };
        // Ce qui manque au 2e champ lui-même ne se cache pas sous la raison du 1er.
        let own = self.loss.is_some() || self.hole.is_some() || self.unreadable;
        match (self.start_lost, self.first_cut.filter(|_| !own)) {
            (Some(why), _) => start(why, self.lost_packets),
            (None, Some(why)) => start(why, None),
            (None, None) => received(damaged),
        }
    }
}

/// Entrée de l'image perdue `lost` : PTS du flux et son origine, DTS déduit.
fn lost_record(
    lost: &LostPicture,
    (key, pts_source): (i64, StampSource),
    dts: Option<i64>,
) -> Record {
    let (integrity, lost_packets, detail) = Integrity::StartLost(LostStart {
        why: lost.why,
        count: lost.count,
        packets: lost.packets,
    })
    .to_parts();
    Record {
        start_packet: lost.start.packet_offset,
        end_packet: lost.end.packet_offset,
        pts: key,
        pts_raw: key,
        dts: dts.unwrap_or(0),
        pes_packet: lost.offset,
        packet_index: lost.packet_index,
        size: u32::try_from(lost.es_end - lost.es_start).unwrap_or(u32::MAX),
        pres_idx: 0,
        pres_span: 0,
        packet_span: u32::try_from(lost.last_packet.saturating_sub(lost.packet_index))
            .unwrap_or(u32::MAX),
        start_skip: lost.start.skip,
        end_skip: lost.end.skip,
        flags: FLAG_ESTIMATED | FLAG_DAMAGED,
        params: ParamSet::EMPTY,
        nal_type: 0,
        fields: lost.fields,
        picture: PictureType::Unknown,
        rap: RapTag::None,
        leading: Leading::None,
        stamps: StampFlags::NONE,
        display_fields: 0,
        integrity,
        lost_packets,
        origins: origins_of(pts_source, dts.is_some(), true),
        detail,
    }
}

/// Entrée sans instant des octets `part`, reçus avant le premier début de PES.
fn head_entry((why, count): (LostWhy, LostCount), part: &Head, fields: u8) -> LostPicture {
    let start = EsPos {
        packet_offset: part.offset,
        skip: 0,
    };
    // Trop grande pour être relue : une position vide.
    let read = part.bytes <= MAX_AU_BYTES as u64;
    LostPicture {
        why,
        count,
        packets: None,
        pts: None,
        dts: None,
        fields,
        es_start: 0,
        es_end: if read { part.bytes } else { 0 },
        start,
        end: if read { part.end } else { start },
        packet_index: part.packet,
        last_packet: if read { part.last_packet } else { part.packet },
        offset: part.offset,
        first_of: None,
        soft: false,
    }
}

/// Durée affichée de deux champs ([`AuInfo::display_fields`]) ; 0 : inconnue.
fn both_shown(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 { 0 } else { a + b }
}

/// Point de reprise en attente de son image R.
#[derive(Debug, Clone, Copy)]
struct Recovery {
    /// Recherche de R ; `capped` : fenêtre non résolue (`pres_span = u32::MAX`).
    search: RecoverySearch,
    /// Index de décodage de R.
    r: Option<u32>,
    /// Fermé par un nouveau segment : `r` est le 1er index du segment suivant, et
    /// `pres_span` court jusqu'à la fin du segment du RAP.
    closed: bool,
}

impl Recovery {
    /// Prend en compte l'AU `decode_idx` (de référence ou non).
    fn see(&mut self, decode_idx: u32, reference: bool, poc: Option<Poc>) {
        if self.r.is_none() {
            self.r = self.search.see(decode_idx, reference, poc);
        }
    }
}

/// Entrée vue, pas encore publiée.
#[derive(Debug, Clone, Copy)]
struct PendingEntry {
    rec: Record,
    recovery: Option<Recovery>,
    /// Segment de PTS (voir le module).
    seg: u32,
}

impl PendingEntry {
    fn is_rap(&self) -> bool {
        self.rec.rap != RapTag::None
    }
}

/// Entrées à ajouter à un [`VideoIndex`].
#[derive(Debug, Default)]
struct Batch {
    records: Vec<Record>,
    by_pres: Vec<u32>,
    /// Segments touchés par le lot, dans l'ordre (le 1er peut continuer le dernier publié).
    segments: Vec<Segment>,
    /// Positions des access units écartées depuis le lot précédent.
    skipped: Vec<u64>,
}

impl Batch {
    /// Lignes de détail du lot, `RECORD_BYTES` octets par entrée.
    fn rows(&self) -> Vec<u8> {
        let mut rows = Vec::with_capacity(self.records.len() * RECORD_BYTES);
        for r in &self.records {
            r.to_bytes(&mut rows);
        }
        rows
    }

    /// Entrées compactes (le `decode_idx` n'est pas lu par `FrameIndex::push`).
    fn entries(&self, first: u32) -> Vec<FrameEntry> {
        (first..)
            .zip(&self.records)
            .map(|(d, r)| r.entry(d))
            .collect()
    }
}

/// PTS récents (comptés : un PTS réel peut se répéter).
#[derive(Debug, Default)]
struct RecentPts {
    order: VecDeque<i64>,
    count: BTreeMap<i64, u32>,
}

impl RecentPts {
    fn contains(&self, pts: i64) -> bool {
        self.count.contains_key(&pts)
    }

    fn insert(&mut self, pts: i64) {
        *self.count.entry(pts).or_insert(0) += 1;
        self.order.push_back(pts);
        if self.order.len() > RECENT_PTS
            && let Some(old) = self.order.pop_front()
            && let Some(n) = self.count.get_mut(&old)
        {
            *n -= 1;
            if *n == 0 {
                self.count.remove(&old);
            }
        }
    }
}

/// Signé de `a - b` modulo 2^33, ramené dans [-2^32, 2^32).
pub(crate) fn wrap_diff(a: u64, b: u64) -> i64 {
    let d = i64::try_from(a.wrapping_sub(b) & MASK_33).unwrap_or(0);
    if d >= 1 << 32 { d - (1 << 33) } else { d }
}

/// Candidat de la règle du préfixe : RAP `k` dont le maximum `pm` des PTS du flux de [début du
/// segment, k) reste sous tous les PTS de [k, …) du même segment examinés depuis.
#[derive(Debug, Clone, Copy)]
struct Cand {
    k: u32,
    pm: i64,
    seg: u32,
    /// `k` ouvre un segment (le segment précédent est alors entièrement publiable).
    seg_start: bool,
}

/// État incrémental de la règle du préfixe L (R16) : chaque entrée en attente est examinée une
/// fois à son ajout (deux s'il attend un point de reprise), chaque candidat retiré une fois ;
/// une coupe forcée reprend l'examen à zéro, au plus une fois par moitié de plafond.
#[derive(Debug)]
struct PrefixScan {
    /// Prochaine entrée à examiner (index de décodage).
    pos: u32,
    /// Les points de reprise examinés ont leur R avant `need`.
    need: u32,
    /// Maximum des PTS du flux examinés dans le segment `seg`.
    prefix_max: i64,
    seg: Option<u32>,
    /// Examen arrêté après ce point de reprise non résolu : aucune coupe au-delà.
    stalled: Option<u32>,
    /// Candidats vivants, `k` et `pm` croissants dans un segment.
    cands: VecDeque<Cand>,
}

impl PrefixScan {
    fn at(pos: u32, seg: u32, prefix_max: Option<i64>) -> Self {
        PrefixScan {
            pos,
            need: pos,
            prefix_max: prefix_max.unwrap_or(i64::MIN),
            seg: Some(seg),
            stalled: None,
            cands: VecDeque::new(),
        }
    }
}

/// DTS d'un segment : un DTS explicite (champ du PES) ou l'absence d'image B rendent `DTS = PTS`
/// digne de foi quand le PES n'en porte pas ; des B sans aucun DTS disent un flux réordonné sans
/// DTS (non conforme).
#[derive(Debug, Clone, Copy, Default)]
struct DtsTrust {
    explicit: bool,
    b_frames: bool,
}

impl DtsTrust {
    fn trusted(self) -> bool {
        self.explicit || !self.b_frames
    }
}

/// Genre d'une entrée pour l'écart PTS − DTS (place en présentation d'une image sans PTS).
#[derive(Debug, Clone, Copy)]
enum Kind {
    Rap = 0,
    Reference = 1,
    NonReference = 2,
}

/// Construit les entrées d'un PID à partir des AU résolues, en ordre de décodage, et décide du
/// préfixe publiable.
///
/// - `RapClass` devient `RapKind` (`ma_es::rap_kind`) ; `Intra { closed_gop: false,
///   broken_link: true }` donne `Bla` (avec `closed_gop`, `broken_link` est sans effet).
/// - `Recovery { frame_cnt }` (borné à 256) : R est la 1re AU, à partir du RAP, telle que
///   [RAP, R) compte `frame_cnt` AU de référence ; `pres_span = pres(R) − pres(RAP)`, borné à 0.
///   Sans R en fin de flux (ou de lot forcé), `pres_span` couvre toutes les images présentées à
///   partir du RAP ; sans R à la fin de son segment, jusqu'à la fin du segment.
/// - Point de reprise HEVC : R est cherchée par POC ([`RecoverySearch`]).
/// - Images de tête : HEVC d'après le découpeur (type de NAL, POC après un point de reprise) ;
///   H.264 et MPEG-2, une AU non RAP présentée avant le dernier RAP (ordre de décodage) est `Skippable`, `Decodable` si ce RAP est une
///   `Idr` ou une `Intra` de GOP fermé. Avant le 1er RAP du flux : `None` (le Navigator rend
///   alors `BeforeFirstRap` ; les RASL d'une 1re CRA rendent `LeadingOfFirstRap`).
struct EntryBuilder {
    pid: u16,
    codec: Codec,
    /// AU qui attendent la suite pour former une entrée : le 1er champ d'une paire possible, ou une AU
    /// au début perdu et ce qui la suit, jusqu'à savoir si elle est un champ (`MAX_HELD`).
    held: VecDeque<ResolvedAu>,
    /// Parité du 1er champ de la dernière paire.
    first_field: Option<Field>,
    /// Écart de PTS des champs de la dernière paire dont les deux en ont un.
    field_gap: Option<u64>,
    pts_unwrap: TsUnwrapper,
    /// DTS de l'entrée précédente (réel, ou estimé sur la grille des durées d'image).
    last_dts: Option<i64>,
    /// Dernier DTS réel du segment courant et son index de décodage.
    dts_prev: Option<(i64, u32)>,
    /// Derniers écarts de DTS réels du segment, par image (au plus `PTS_DIFFS`).
    dts_steps: VecDeque<i64>,
    /// 1re entrée de la tête du segment estimée faute de PTS, tant qu'aucun instant réel n'est
    /// lu dans le segment : recalée sur le 1er (`reanchor`).
    head: Option<u32>,
    /// Des images en nombre inconnu manquent depuis `dts_prev` : l'écart suivant n'est pas appris.
    uncounted: bool,
    /// PTS (33 bits) de la dernière entrée datée du segment, et sa valeur déroulée.
    anchor: Option<(u64, i64)>,
    /// Ce que le segment a montré de ses DTS (écarts de DTS dignes de foi ou non).
    seg_dts: DtsTrust,
    /// Derniers PTS réels lus du segment courant (au plus `PTS_DIFFS`).
    seg_pts: VecDeque<i64>,
    /// Durée d'image connue d'un segment antérieur (ou du PID avant son départ).
    known_step: Option<i64>,
    /// PTS − DTS de la dernière entrée réelle de chaque genre ([`Kind`]).
    delays: [Option<i64>; 3],
    /// Durée d'image lue avant chaque segment pas encore ancré (R20) : (segment, durée).
    seg_steps: VecDeque<(u32, i64)>,
    recent: RecentPts,
    /// PTS du dernier RAP et images de tête décodables.
    last_rap: Option<(i64, bool)>,
    pending: Vec<PendingEntry>,
    /// Octets d'ES des entrées en attente.
    pending_bytes: u64,
    /// Index de décodage des points de reprise non résolus (⊂ `pending`, donc bornés).
    unresolved: Vec<u32>,
    /// Entrées déjà publiées.
    base: u32,
    /// Segment courant et PTS maximal vu dans ce segment.
    seg: u32,
    seg_max: Option<i64>,
    /// Offset du paquet d'un `discontinuity_indicator` du PCR, qui attend le 1er RAP commencé
    /// à partir de ce paquet : un RAP de l'ancienne base de temps, encore en cours à la
    /// discontinuité (terminé par un paquet suivant), n'ouvre pas le segment.
    discontinuity: Option<u64>,
    /// La discontinuité attendue est déclarée hors bande (segment HLS marqué, segment perdu) :
    /// le segment s'ouvre sans `ts-pts-discontinuity` (une jonction annoncée n'est pas un défaut).
    declared: bool,
    /// Offset de la dernière limite reconstituée pas encore suivie d'un RAP daté
    /// (`IndexOptions::soft_boundaries`) : un `ts-pts-discontinuity` levé à ce RAP est marqué
    /// `reconstructed`.
    soft: Option<u64>,
    /// Segment de la dernière entrée décidée (avant la dernière coupe de `cuts`, ou publiée) et
    /// PTS (du flux) maximal décidé dans ce segment.
    decided_seg: u32,
    decided_max: Option<i64>,
    /// Coupes décidées et pas encore publiées (index de décodage de fin de lot, croissants).
    cuts: VecDeque<u32>,
    /// Octets d'ES des entrées en attente avant la dernière coupe décidée.
    decided_bytes: u64,
    /// Tests : entrées examinées par la règle du préfixe depuis la création (borne de coût,
    /// R16).
    #[cfg(test)]
    scan_work: u64,
    /// Examen incrémental de la règle du préfixe.
    scan: PrefixScan,
    /// Index de décodage du dernier RAP ajouté.
    last_rap_at: Option<u32>,
    /// Tests : chaque coupe décidée est comparée au calcul complet (`cut_from`).
    #[cfg(test)]
    check_cuts: bool,
    /// Dernier PTS de l'index publié (R20 : les suivants le dépassent).
    last_pts: Option<i64>,
    /// Le même, sans les clés des PTS inconnus : le segment suivant se place d'après lui.
    last_dated: Option<i64>,
    /// Segment en cours de publication et son décalage (PTS de l'index − PTS du flux).
    offset: Option<(u32, i64)>,
    /// Événements de syntaxe en attente de leur entrée (voir [`SyntaxEvents`]).
    events: SyntaxEvents,
    /// Positions des access units écartées depuis le dernier lot ([`VideoIndex`]).
    skipped: Vec<u64>,
    /// Offset du dernier paquet de la dernière access unit reçue ou écartée.
    last_end_offset: u64,
    /// Images perdues ou abîmées, et segments absents, dont dépendent les suivantes.
    taint: Taint,
    /// Offsets où reprend le flux après un segment absent, tant qu'aucune image publiée ne les a atteints.
    absent: VecDeque<u64>,
}

impl EntryBuilder {
    /// `last_pts` : dernier PTS de l'index déjà publié pour ce PID (PID qui revient).
    fn new(pid: u16, codec: Codec, base: u32, last_pts: Option<i64>) -> Self {
        EntryBuilder {
            pid,
            codec,
            held: VecDeque::new(),
            first_field: None,
            field_gap: None,
            pts_unwrap: TsUnwrapper::new(33),
            last_dts: None,
            dts_prev: None,
            dts_steps: VecDeque::with_capacity(PTS_DIFFS),
            head: None,
            uncounted: false,
            anchor: None,
            seg_dts: DtsTrust::default(),
            seg_pts: VecDeque::with_capacity(PTS_DIFFS),
            known_step: None,
            delays: [None; 3],
            seg_steps: VecDeque::new(),
            recent: RecentPts::default(),
            last_rap: None,
            pending: Vec::new(),
            pending_bytes: 0,
            unresolved: Vec::new(),
            base,
            seg: 0,
            seg_max: None,
            discontinuity: None,
            declared: false,
            soft: None,
            decided_seg: 0,
            decided_max: None,
            cuts: VecDeque::new(),
            decided_bytes: 0,
            #[cfg(test)]
            scan_work: 0,
            scan: PrefixScan::at(base, 0, None),
            last_rap_at: None,
            #[cfg(test)]
            check_cuts: false,
            last_pts,
            last_dated: last_pts,
            offset: None,
            events: SyntaxEvents::new(codec, u32::from(pid), Some(pid)),
            skipped: Vec::new(),
            last_end_offset: 0,
            taint: Taint::default(),
            absent: VecDeque::new(),
        }
    }

    /// Entrées ajoutées jusqu'ici (rang de la prochaine).
    fn added(&self) -> u32 {
        self.base
            .saturating_add(u32::try_from(self.pending.len()).unwrap_or(u32::MAX))
    }

    /// Access unit écartée, commencée à l'offset `at` s'il est connu.
    fn skip(&mut self, at: Option<u64>) {
        self.last_end_offset = at.unwrap_or(0).max(self.last_end_offset);
        if self.skipped.len() < MAX_SKIPPED {
            self.skipped.push(self.last_end_offset);
        }
    }

    fn push(&mut self, au: ResolvedAu, sink: &mut dyn MessageSink) {
        self.last_end_offset = au.end.packet_offset;
        self.held.push_back(au);
        self.settle(false, sink);
    }

    /// Fin du flux : ce qui attendait une suite devient une ou plusieurs entrées.
    fn flush(&mut self, sink: &mut dyn MessageSink) {
        self.settle(true, sink);
    }

    /// Ajoute les entrées que les AU retenues suffisent à former ; `end` : aucune autre ne vient.
    fn settle(&mut self, end: bool, sink: &mut dyn MessageSink) {
        while let Some(paired) = self.next_is_pair(end) {
            let Some(mut first) = self.held.pop_front() else {
                return;
            };
            let second = if paired { self.held.pop_front() } else { None };
            if let Some(s) = &second {
                self.join(&mut first, s);
            }
            self.add(first, second, sink);
        }
    }

    /// La 1re AU retenue forme une image avec la suivante ; `None` : à dire plus tard (ou aucune AU).
    fn next_is_pair(&self, end: bool) -> Option<bool> {
        let a = self.held.front()?;
        let frame = a.alone || (a.start_lost.is_none() && a.meta.field == Field::Frame);
        let Some(b) = self.held.get(1).filter(|_| !frame) else {
            return (frame || end).then_some(false);
        };
        if a.es_end != b.es_start || b.alone {
            return Some(false);
        }
        match (a.start_lost, b.start_lost) {
            (None, None) => Some(self.complementary(a, b)),
            (None, Some(_)) => Some(true),
            (Some(_), None) => self.lost_field_before(a, b, end),
            (Some(_), Some(_)) => self.both_fields_lost(a, b, end),
        }
    }

    /// `b` est le champ complémentaire de `a`, qu'il suit immédiatement.
    fn complementary(&self, a: &ResolvedAu, b: &ResolvedAu) -> bool {
        let opposite = matches!(
            (a.meta.field, b.meta.field),
            (Field::Top, Field::Bottom) | (Field::Bottom, Field::Top)
        );
        let same_frame = self.codec != Codec::H264
            || (a.meta.frame_num.is_some() && a.meta.frame_num == b.meta.frame_num);
        opposite && same_frame && a.es_end == b.es_start
    }

    /// `a`, au début perdu, est le 1er champ de l'image dont `b`, lue, est le 2e : la parité des 1ers
    /// champs le dit. Avant la 1re paire, l'AU d'après le dit : soit `b` fait une paire avec elle (`a`
    /// est une autre image, entière), soit `b` a déjà la sienne.
    fn lost_field_before(&self, a: &ResolvedAu, b: &ResolvedAu, end: bool) -> Option<bool> {
        if b.meta.field == Field::Frame {
            return Some(false);
        }
        if let Some(first) = self.first_field {
            return Some(b.meta.field != first);
        }
        let Some(c) = self.held.get(2) else {
            return end.then_some(true);
        };
        if c.start_lost.is_none() {
            if !self.complementary(b, c) {
                return Some(true);
            }
            // Après un champ de référence, `frame_num` ne reste le même que pour le 2e champ de son
            // image : aucun PTS ne peut dire le contraire.
            if self.codec == Codec::H264 && b.meta.reference {
                return Some(false);
            }
        }
        Some(match (pts_gap(a, b), pts_gap(b, c)) {
            // Deux champs d'une image sont à une demi-durée d'image, le plus petit écart possible.
            (Some(ab), Some(bc)) => is_field_gap(ab, bc),
            // PTS sur les 1ers champs seulement.
            _ if b.pts.is_none() => true,
            _ if c.pts.is_none() => false,
            // `a` n'est pas datée : seul `frame_num` (H.264) dit que `b` et `c` vont ensemble.
            _ => self.codec != Codec::H264 || c.start_lost.is_some(),
        })
    }

    /// `a` et `b`, toutes deux au début perdu, sont les deux champs d'une image : leur écart de PTS est
    /// celui de deux champs. Avant la 1re paire, la 1re AU lue ensuite dit si la vidéo est codée par
    /// champs, et la suivante cet écart.
    fn both_fields_lost(&self, a: &ResolvedAu, b: &ResolvedAu, end: bool) -> Option<bool> {
        let ab = pts_gap(a, b);
        if let Some(field) = self.field_gap {
            return Some(ab.is_none_or(|ab| is_field_gap(ab, field)));
        }
        if self.first_field.is_some() {
            return Some(ab.is_none());
        }
        let Some(i) = (2..self.held.len()).find(|&i| self.held[i].start_lost.is_none()) else {
            return (end || self.held.len() > MAX_HELD).then_some(false);
        };
        let read = &self.held[i];
        if read.meta.field == Field::Frame {
            return Some(false);
        }
        let near = match self.held.get(i + 1) {
            Some(next) => next,
            None if end => &self.held[i - 1],
            None => return None,
        };
        Some(match (ab, pts_gap(read, near)) {
            (Some(ab), Some(field)) => is_field_gap(ab, field),
            _ => ab.is_none(),
        })
    }

    /// `second` complète l'image de `first` : ce que la paire apprend, et ce qu'un 1er champ au début
    /// perdu tient du 2e.
    fn join(&mut self, first: &mut ResolvedAu, second: &ResolvedAu) {
        self.field_gap = pts_gap(first, second).or(self.field_gap);
        match (first.start_lost, second.start_lost) {
            (None, _) => self.first_field = Some(first.meta.field),
            (Some(_), Some(_)) => {
                first.lost_packets = at_least(first.lost_packets, second.lost_packets);
            }
            (Some(_), None) => {
                self.first_field = Some(match second.meta.field {
                    Field::Top => Field::Bottom,
                    _ => Field::Top,
                });
                first.start_lost = None;
                // Un point d'accès commence par son 1er champ : celui-ci n'en est plus un. Un 2e champ
                // P suit aussi bien un I qu'un P.
                let picture = match second.meta.picture {
                    PictureType::P => PictureType::Unknown,
                    known => known,
                };
                first.meta = AuMeta {
                    picture,
                    rap: RapClass::None,
                    params: first.meta.params,
                    captions: first.meta.captions,
                    ends: first.meta.ends,
                    ..second.meta
                };
            }
        }
    }

    /// Durée d'image lue dans le segment courant, `None` sans au moins deux PTS ou DTS réels : la
    /// plus petite de deux médianes, celle des écarts positifs entre ses derniers PTS lus triés
    /// (ordre de présentation, images B comprises) et celle des écarts de DTS par image entre
    /// entrées réelles (justes quand des AU n'ont pas de PTS), comptée seulement si le segment a
    /// porté un DTS explicite ou n'a pas d'image B. Sur un flux conforme, chacune vaut au moins
    /// une durée d'image et l'une des deux la vaut : la plus petite est la bonne. Un flux
    /// réordonné sans DTS (non conforme) n'a que la 1re, jamais sous une durée d'image.
    fn segment_step(&self) -> Option<i64> {
        fn median(mut v: Vec<i64>) -> Option<i64> {
            v.sort_unstable();
            v.get(v.len() / 2).copied()
        }
        let mut p: Vec<i64> = self.seg_pts.iter().copied().collect();
        p.sort_unstable();
        let gaps = median(
            p.windows(2)
                .map(|w| w[1] - w[0])
                .filter(|&x| x > 0)
                .collect(),
        );
        let dts = median(self.dts_steps.iter().copied().collect());
        match (gaps, dts) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Durée d'image : celle du segment courant, à défaut la dernière connue de la piste, 3600
    /// s'il n'y en a jamais eu. Ne dépend que des AU lues.
    fn frame_step(&self) -> i64 {
        self.segment_step()
            .or(self.known_step)
            .unwrap_or(DEFAULT_PTS_STEP)
    }

    /// Durée d'image connue (`None` : jamais lue), gardée quand la piste est figée.
    fn known(&self) -> Option<i64> {
        self.segment_step().or(self.known_step)
    }

    /// Reprise d'un PID revenu dans le segment `seg`, une durée d'image `step` (lue avant son
    /// départ) après son dernier PTS publié.
    fn resume(&mut self, seg: u32, step: Option<i64>) {
        self.seg = seg;
        self.decided_seg = seg;
        self.known_step = step;
        self.seg_steps
            .push_back((seg, step.unwrap_or(DEFAULT_PTS_STEP)));
    }

    /// Durée d'image lue avant le segment `seg` (oubliée pour les segments antérieurs).
    fn step_before(&mut self, seg: u32) -> i64 {
        while let Some(&(s, step)) = self.seg_steps.front() {
            if s > seg {
                break;
            }
            self.seg_steps.pop_front();
            if s == seg {
                return step;
            }
        }
        DEFAULT_PTS_STEP
    }

    /// PTS et DTS estimés d'une entrée sans PTS (`ts-au-no-pts`) : DTS = DTS précédent + durée
    /// d'image (grille de décodage), PTS = DTS + écart PTS − DTS de la dernière entrée réelle
    /// du même genre (point d'accès, référence, non-référence : place de l'image en
    /// présentation), augmenté de 1 tant qu'il existe parmi les PTS récents.
    fn estimate(&self, kind: Kind) -> (i64, i64) {
        let dts = self
            .last_dts
            .map_or(0, |d| d.saturating_add(self.frame_step()));
        let delay = self.delays[kind as usize]
            .or_else(|| self.delays.iter().flatten().next().copied())
            .unwrap_or(0);
        let mut pts = dts.saturating_add(delay);
        while self.recent.contains(pts) {
            pts += 1;
        }
        (pts, dts)
    }

    /// Recale la tête estimée du segment (entrées `h..`, sans instant réel) sur le 1er DTS réel
    /// `dts` (celui de l'entrée réelle) : décalage uniforme qui met la dernière entrée de la tête
    /// une durée d'image avant lui en ordre de décodage (son PTS garde l'écart PTS − DTS de son
    /// genre) ; `last_dts` devient `dts` lui-même. Le dernier RAP vu (`last_rap`), s'il est dans
    /// la tête, suit le même décalage : le genre de tête des images suivantes (H.264) se juge
    /// dans le repère réel. Les entrées de la tête sont encore en attente et non décidées, sauf
    /// si une coupe a été décidée dans la tête (au moins trois RAP sans PTS, ou coupe forcée) :
    /// la tête (et `last_rap`) garde alors ses PTS estimés depuis 0, et R20 (PTS d'index au
    /// moins le précédent + 1) garde l'index unique et croissant, avec un écart de repère dans
    /// le segment.
    fn reanchor(&mut self, h: u32, dts: i64) {
        let expected = self
            .last_dts
            .map_or(0, |d| d.saturating_add(self.frame_step()));
        let shift = dts.saturating_sub(expected);
        let from = self.base + u32::try_from(self.decided()).unwrap_or(u32::MAX);
        if shift == 0 || h < from {
            return;
        }
        let mut max = None;
        for e in &mut self.pending[(h - self.base) as usize..] {
            e.rec.pts = e.rec.pts.saturating_add(shift);
            e.rec.pts_raw = e.rec.pts;
            self.recent.insert(e.rec.pts);
            max = max.max(Some(e.rec.pts));
        }
        self.seg_max = max;
        // `last_dts` : le DTS de l'entrée réelle qui déclenche le recalage.
        self.last_dts = Some(expected.saturating_add(shift));
        if let Some((pts, _)) = &mut self.last_rap
            && self.pending[(h - self.base) as usize..]
                .iter()
                .any(PendingEntry::is_rap)
        {
            *pts = pts.saturating_add(shift);
        }
        // L'examen de la règle du préfixe a lu la tête avant le recalage : même décalage.
        if self.scan.seg == Some(self.seg) {
            if self.scan.prefix_max != i64::MIN {
                self.scan.prefix_max = self.scan.prefix_max.saturating_add(shift);
            }
            for c in &mut self.scan.cands {
                if c.seg == self.seg && c.pm != i64::MIN {
                    c.pm = c.pm.saturating_add(shift);
                }
            }
        }
    }

    /// Lit les instants d'une entrée réelle : écart de DTS par image, PTS du segment, écart
    /// PTS − DTS de son genre (`None` : genre inconnu).
    fn learn(&mut self, pts: i64, dts: i64, decode_idx: u32, kind: Option<Kind>) {
        // Sans aucun DTS explicite, des images B disent un flux réordonné sans DTS (non
        // conforme) : `DTS = PTS` n'y est pas un instant de décodage, et l'écart par image
        // pourrait passer sous une durée d'image.
        let trusted = self.seg_dts.trusted();
        if let Some((d0, i0)) = self.dts_prev
            && decode_idx > i0
            && trusted
            && !self.uncounted
        {
            let step = (dts - d0) / i64::from(decode_idx - i0);
            if step > 0 {
                if self.dts_steps.len() == PTS_DIFFS {
                    self.dts_steps.pop_front();
                }
                self.dts_steps.push_back(step);
            }
        }
        self.dts_prev = Some((dts, decode_idx));
        self.uncounted = false;
        if self.seg_pts.len() == PTS_DIFFS {
            self.seg_pts.pop_front();
        }
        self.seg_pts.push_back(pts);
        if let Some(kind) = kind {
            self.delays[kind as usize] = Some(pts - dts);
        }
        self.last_dts = Some(dts);
    }

    /// Discontinuité déclarée atteinte par le paquet d'offset `offset` : le 1er RAP commencé à
    /// partir de ce paquet ouvre un segment de PTS, sans `ts-pts-discontinuity`.
    fn declare(&mut self, offset: u64, absent: bool) {
        if absent {
            self.absent.push_back(offset);
        }
        self.discontinuity.get_or_insert(offset);
        self.declared = true;
    }

    /// Limite reconstituée atteinte par le paquet d'offset `offset` : le 1er RAP daté commencé à
    /// partir de ce paquet marque son éventuel `ts-pts-discontinuity` (seule la gravité et la
    /// marque changent : aucun segment n'est ouvert pour elle).
    fn soft(&mut self, offset: u64) {
        self.soft = Some(offset);
    }

    /// Ouvre un segment de PTS à l'entrée `decode_idx` (`ts-pts-discontinuity`, sauf à une
    /// discontinuité déclarée : `quiet` ; marqué `reconstructed` après une limite reconstituée :
    /// `soft`) : les points de reprise non résolus du segment qui se termine sont fermés.
    fn new_segment(
        &mut self,
        decode_idx: u32,
        offset: u64,
        (quiet, soft): (bool, bool),
        sink: &mut dyn MessageSink,
    ) {
        if !quiet {
            let m = Message::new(
                &PTS_DISCONTINUITY,
                Severity::Warning,
                Family::Video,
                SUB_FAMILY,
            )
            .param("pid", Param::Pid(self.pid))
            .at(offset)
            .pid(self.pid)
            .frame(decode_idx);
            sink.push(if soft { m.at_soft_boundary() } else { m });
        }
        for d in std::mem::take(&mut self.unresolved) {
            if let Some(rc) = self
                .pending
                .get_mut((d - self.base) as usize)
                .and_then(|e| e.recovery.as_mut())
            {
                rc.r = Some(decode_idx);
                rc.closed = true;
            }
        }
        if let Some(step) = self.segment_step() {
            self.known_step = Some(step);
        }
        self.seg_steps.push_back((self.seg + 1, self.frame_step()));
        self.seg += 1;
        self.seg_max = None;
        // Repère du nouveau segment : une AU sans PTS avant son 1er instant réel est estimée à
        // partir de 0 (elle passe avant ses images réelles), jamais dans l'ancien repère. Les
        // écarts PTS − DTS (structure des GOP) et la durée d'image restent.
        self.last_dts = None;
        self.head = None;
        self.uncounted = false;
        self.dts_prev = None;
        self.dts_steps.clear();
        self.seg_dts = DtsTrust::default();
        self.seg_pts.clear();
        self.pts_unwrap = TsUnwrapper::new(33);
    }

    /// PTS (déroulé, ou estimé avec `ts-au-no-pts`) et DTS d'une entrée ; un RAP peut ouvrir un
    /// segment.
    fn timestamps(
        &mut self,
        first: &ResolvedAu,
        second: Option<&ResolvedAu>,
        decode_idx: u32,
        sink: &mut dyn MessageSink,
    ) -> (i64, Option<i64>) {
        let timed = if first.pts.is_some() {
            Some(first)
        } else {
            second.filter(|s| s.pts.is_some())
        };
        let raw = timed.and_then(|t| t.pts.map(|p| (p, t.dts)));
        let mut unwrapped = raw.map(|(p, _)| self.pts_unwrap.unwrap(p));
        if first.meta.rap != RapClass::None {
            // Une tête estimée (sans instant réel) ne donne pas de repère où reculer.
            let backwards = self.head.is_none()
                && matches!((unwrapped, self.seg_max),
                (Some(p), Some(m)) if p < m.saturating_sub(SEGMENT_BACKSTEP));
            let discontinuity = self
                .discontinuity
                .is_some_and(|at| first.start.packet_offset >= at);
            // 1er RAP daté après une limite reconstituée : seul endroit où le saut de PTS de la
            // limite peut être vu.
            let soft = raw.is_some() && self.soft.is_some_and(|at| first.start.packet_offset >= at);
            if soft {
                self.soft = None;
            }
            if self.seg_max.is_some() && (discontinuity || backwards) {
                let quiet = discontinuity && self.declared;
                self.new_segment(decode_idx, first.start.packet_offset, (quiet, soft), sink);
                unwrapped = raw.map(|(p, _)| self.pts_unwrap.unwrap(p));
            }
            if discontinuity {
                self.discontinuity = None;
                self.declared = false;
            }
        }
        if let (Some((p, d)), Some(pts)) = (raw, unwrapped)
            && let Some(h) = self.head.take()
        {
            self.reanchor(h, pts - d.map_or(0, |d| wrap_diff(p, d)));
        }
        let kind = if first.meta.rap != RapClass::None {
            Kind::Rap
        } else if first.meta.reference || second.is_some_and(|s| s.meta.reference) {
            Kind::Reference
        } else {
            Kind::NonReference
        };
        self.seg_dts.b_frames |= first.meta.picture == PictureType::B
            || second.is_some_and(|s| s.meta.picture == PictureType::B);
        let (pts, dts) = if let (Some((p, d)), Some(pts)) = (raw, unwrapped) {
            self.seg_dts.explicit |= d.is_some();
            let dts = pts - d.map_or(0, |d| wrap_diff(p, d));
            let known = first.meta.picture != PictureType::Unknown;
            self.learn(pts, dts, decode_idx, known.then_some(kind));
            self.anchor = Some((p, pts));
            (pts, Some(dts))
        } else {
            sink.push(
                Message::new(&AU_NO_PTS, Severity::Warning, Family::Video, SUB_FAMILY)
                    .param("pid", Param::Pid(self.pid))
                    .at(first.start.packet_offset)
                    .pid(self.pid)
                    .frame(decode_idx),
            );
            let (pts, dts) = self.estimate(kind);
            self.last_dts = Some(dts);
            if self.dts_prev.is_none() && self.head.is_none() {
                self.head = Some(decode_idx);
            }
            (pts, None)
        };
        self.seg_max = self.seg_max.max(Some(pts));
        self.recent.insert(pts);
        (pts, dts)
    }

    /// Point d'accès et image de tête d'une entrée de PTS `pts`.
    fn classify(&mut self, meta: &AuMeta, pts: i64) -> (RapTag, Leading) {
        // Début perdu, ou champ P seul lu : ni son type ni son rôle ne sont sus.
        if meta.picture == PictureType::Unknown {
            return (RapTag::None, Leading::None);
        }
        // Correspondance partagée avec l'index d'ES brut (`ma_es::rap_kind`) ; le `pres_span` d'un
        // `Recovery` est gardé à part (`Record::pres_span`).
        let rap = RapTag::of(ma_es::rap_kind(meta.rap, 0));
        let decodable_leading = match meta.rap {
            RapClass::Idr => true,
            RapClass::Intra { closed_gop, .. } => closed_gop,
            _ => false,
        };
        let leading = if self.codec == Codec::Hevc {
            match meta.leading {
                Some(NalLeading::Skippable) => Leading::Skippable,
                Some(NalLeading::Decodable) => Leading::Decodable,
                None => Leading::None,
            }
        } else {
            match self.last_rap {
                Some((rap_pts, true)) if rap == RapTag::None && pts < rap_pts => Leading::Decodable,
                Some((rap_pts, false)) if rap == RapTag::None && pts < rap_pts => {
                    Leading::Skippable
                }
                _ => Leading::None,
            }
        };
        if rap != RapTag::None {
            self.last_rap = Some((pts, decodable_leading));
        }
        (rap, leading)
    }

    /// Fait avancer les points de reprise en attente ; rend celui de l'entrée si c'en est un.
    fn recoveries(&mut self, meta: &AuMeta, decode_idx: u32, reference: bool) -> Option<Recovery> {
        for &d in &self.unresolved {
            if let Some(rc) = self
                .pending
                .get_mut((d - self.base) as usize)
                .and_then(|e| e.recovery.as_mut())
            {
                rc.see(decode_idx, reference, meta.poc);
            }
        }
        let mut rc = Recovery {
            search: RecoverySearch::of(meta)?,
            r: None,
            closed: false,
        };
        rc.see(decode_idx, reference, meta.poc);
        self.unresolved.push(decode_idx);
        Some(rc)
    }

    /// Message d'une entrée au début perdu ; `soft` : à une limite reconstituée.
    fn start_lost(&self, rec: &Record, soft: bool, decode_idx: u32) -> Message {
        let m = Message::new(
            &PICTURE_START_LOST,
            Severity::Warning,
            Family::Video,
            SUB_FAMILY,
        )
        .param("pid", Param::Pid(self.pid))
        .param("bytes", Param::UInt(u64::from(rec.size)))
        .param("packets", Param::UInt(u64::from(rec.lost_packets)))
        .at(rec.start_packet)
        .pid(self.pid)
        .frame(decode_idx);
        if soft { m.at_soft_boundary() } else { m }
    }

    /// Message d'une perte d'images entières, porté par sa 1re entrée ; `n` : entrées comptées.
    fn missing(&self, lost: &LostPicture, n: u32, decode_idx: u32) -> Message {
        let message = |def| {
            Message::new(def, Severity::Warning, Family::Video, SUB_FAMILY)
                .param("pid", Param::Pid(self.pid))
        };
        let m = match lost.count {
            LostCount::One => message(&PICTURE_MISSING).param("count", Param::UInt(u64::from(n))),
            LostCount::About(n) => {
                message(&PICTURE_MISSING_ABOUT).param("count", Param::UInt(u64::from(n)))
            }
            LostCount::Unknown(doubt) => message(&PICTURE_MISSING_UNKNOWN).param(
                "why",
                Param::Text(
                    match doubt {
                        CountDoubt::ClockBreak => "clock_break",
                        CountDoubt::VariableRate => "variable_rate",
                        CountDoubt::UnequalDurations => "unequal_durations",
                        CountDoubt::SeveralLosses => "several_losses",
                    }
                    .into(),
                ),
            ),
        };
        let m = m.at(lost.offset).pid(self.pid).frame(decode_idx);
        if lost.soft { m.at_soft_boundary() } else { m }
    }

    /// Ajoute l'image perdue `lost`. Ses instants, déduits, n'apprennent rien des autres images : ils ne
    /// touchent ni au déroulement, ni aux durées, ni aux écarts PTS − DTS.
    fn lost(&mut self, lost: &LostPicture, sink: &mut dyn MessageSink) {
        self.settle(true, sink);
        let decode_idx = self.added();
        // Par différence avec une image lue du même segment, jamais par `pts_unwrap`.
        let near = |raw: Option<u64>| {
            let (known, at) = self.anchor?;
            Some(at.saturating_add(wrap_diff(raw?, known)))
        };
        let (pts, dts) = (near(lost.pts), near(lost.dts));
        // PTS inconnu : clé interne, juste après le plus grand PTS lu avant la perte (R20).
        let key = pts.unwrap_or_else(|| self.seg_max.map_or(0, |m| m.saturating_add(1)));
        let pts_source = if pts.is_some() {
            self.recent.insert(key);
            StampSource::Estimated
        } else {
            StampSource::Unknown
        };
        if dts.is_some() {
            self.last_dts = dts;
        }
        self.uncounted |= lost.count != LostCount::One;
        let rec = lost_record(lost, (key, pts_source), dts);
        self.events.attach(
            lost.es_end,
            decode_idx,
            Some(Cause::loss(lost.packet_index)),
        );
        if let Some(n) = lost.first_of {
            sink.push(self.missing(lost, n, decode_idx));
        }
        // Un point de reprise la compte comme image de référence.
        let recovery = self.recoveries(&AuMeta::default(), decode_idx, true);
        self.append(rec, recovery, decode_idx);
    }

    /// Fin d'une image dont le début précède la vidéo : 1re entrée, qui n'apprend rien aux autres.
    fn head(&mut self, h: &HeadPicture, sink: &mut dyn MessageSink) {
        let decode_idx = self.added();
        let head = h.cut.head;
        let why = match h.cut.why {
            LostWhy::BeforePmt | LostWhy::NearPmt => "before_pmt",
            LostWhy::PesStart => "pes_start",
            _ => "capture_start",
        };
        sink.push(
            Message::new(
                &CAPTURE_STARTS_MID_PICTURE,
                Severity::Info,
                Family::Video,
                SUB_FAMILY,
            )
            .param("pid", Param::Pid(self.pid))
            .param("bytes", Param::UInt(head.bytes))
            .param("packets", Param::UInt(u64::from(head.packets)))
            .param("why", Param::Text(why.into()))
            .at(head.offset)
            .pid(self.pid)
            .frame(decode_idx),
        );
        if h.mate && h.cut.loss.is_none() {
            return;
        }
        // Le déroulement part du PTS suivant : le DTS, par différence, peut être négatif.
        let dts = h
            .next
            .and_then(|(pts, back)| Some(i64::try_from(pts).ok()? - back));
        let why = (h.cut.why, LostCount::One);
        let first = head_entry(why, &head, h.fields);
        let rec = lost_record(&first, (UNPLACED, StampSource::Unknown), dts);
        self.append(rec, None, decode_idx);
        if let Some(loss) = h.cut.loss {
            self.after_head(h, &loss, sink);
        }
    }

    /// Perte entre la tête et le premier PES : sans image datée devant elle, rien ne dit combien d'images y
    /// sont. Une entrée, avec les octets reçus après elle.
    fn after_head(&mut self, h: &HeadPicture, loss: &HeadLoss, sink: &mut dyn MessageSink) {
        let decode_idx = self.added();
        let nothing = Head {
            bytes: 0,
            packets: 0,
            offset: loss.offset,
            packet: loss.packet,
            end: EsPos {
                packet_offset: loss.offset,
                skip: 0,
            },
            last_packet: loss.packet,
        };
        let why = match loss.tail {
            Some(_) => LostWhy::PesStart,
            None => LostWhy::Nothing,
        };
        let count = LostCount::Unknown(CountDoubt::VariableRate);
        let missing = LostPicture {
            packets: loss.packets,
            offset: loss.offset,
            first_of: Some(1),
            soft: h.soft,
            ..head_entry((why, count), &loss.tail.unwrap_or(nothing), h.fields)
        };
        sink.push(self.missing(&missing, 1, decode_idx));
        self.uncounted = true;
        let rec = lost_record(&missing, (UNPLACED, StampSource::Unknown), None);
        self.append(rec, None, decode_idx);
    }

    /// Ajoute une entrée (une AU, ou une paire de champs).
    fn add(&mut self, first: ResolvedAu, second: Option<ResolvedAu>, sink: &mut dyn MessageSink) {
        let first = first.without_guesses();
        let decode_idx = self.base + u32::try_from(self.pending.len()).unwrap_or(u32::MAX);
        let last = second.unwrap_or(first);
        let (pts, dts) = self.timestamps(&first, second.as_ref(), decode_idx, sink);
        let meta = first.meta;
        let (rap, leading) = self.classify(&meta, pts);
        let reference = meta.reference || second.is_some_and(|s| s.meta.reference);
        let recovery = self.recoveries(&meta, decode_idx, reference);
        let mut params = meta.params;
        // Un trou entre les deux champs est à la fin du 1er : `first.loss` le compte.
        let loss = first.loss.or(second.and_then(|s| s.loss));
        let damaged = loss.is_some() || first.first_cut.is_some();
        let mut captions = meta.captions;
        let mut ends = meta.ends;
        let mut stamps = first.stamps;
        if matches!(meta.pic_struct, Some(3..=6)) {
            stamps = stamps.with(StampFlags::AS_FIELDS);
        }
        let mut display_fields = meta.display_fields;
        if let Some(s) = second {
            params.insert(s.meta.params);
            captions |= s.meta.captions;
            ends = ends.or(s.meta.ends);
            // Horodatages du 2e champ : ceux de l'entrée si le 1er n'en a pas (`timestamps`).
            let dated = !stamps.pts();
            for (on, flag) in [
                (dated && s.stamps.pts(), StampFlags::PTS),
                (dated && s.stamps.dts(), StampFlags::DTS),
                (s.stamps.forbidden(), StampFlags::FORBIDDEN),
                (s.stamps.trick(), StampFlags::TRICK),
            ] {
                if on {
                    stamps = stamps.with(flag);
                }
            }
            display_fields = both_shown(display_fields, s.meta.display_fields);
        }
        // Les événements de syntaxe situés avant la fin de l'entrée en prennent l'image ; une
        // entrée endommagée leur donne la perte pour cause.
        self.events
            .attach(last.es_end, decode_idx, loss.map(Cause::loss));
        let flags = if dts.is_none() {
            FLAG_ESTIMATED
        } else {
            FLAG_DTS
        } | if damaged { FLAG_DAMAGED } else { 0 }
            | unit_flags(captions, first.random_access, ends);
        let pts_source = match dts {
            None => StampSource::Estimated,
            Some(_) => StampSource::Read,
        };
        let (integrity, lost_packets, detail) = first.integrity(damaged).to_parts();
        let rec = Record {
            start_packet: first.start.packet_offset,
            end_packet: last.end.packet_offset,
            pts,
            pts_raw: pts,
            dts: dts.unwrap_or(0),
            pes_packet: first.pes_packet,
            packet_index: first.packet_index,
            size: u32::try_from(last.es_end - first.es_start).unwrap_or(u32::MAX),
            pres_idx: 0,
            pres_span: 0,
            packet_span: u32::try_from(last.last_packet.saturating_sub(first.packet_index))
                .unwrap_or(u32::MAX),
            start_skip: first.start.skip,
            end_skip: last.end.skip,
            flags,
            params,
            nal_type: meta.first_vcl_type,
            fields: 1 + u8::from(second.is_some()),
            picture: meta.picture,
            rap,
            leading,
            stamps,
            display_fields,
            integrity,
            lost_packets,
            origins: origins_of(pts_source, false, reference),
            detail,
        };
        if first.start_lost.is_some() {
            let soft = |au: &ResolvedAu| au.hole.is_some_and(|h| h.soft);
            let soft = soft(&first) || second.as_ref().is_some_and(soft);
            sink.push(self.start_lost(&rec, soft, decode_idx));
        }
        self.append(rec, recovery, decode_idx);
    }

    /// Met l'entrée `decode_idx` en attente de publication, et décide des coupes qu'elle permet.
    fn append(&mut self, rec: Record, recovery: Option<Recovery>, decode_idx: u32) {
        let rap = rec.rap;
        self.pending_bytes += u64::from(rec.size);
        self.pending.push(PendingEntry {
            rec,
            recovery,
            seg: self.seg,
        });
        let unresolved = self.unresolved.len();
        self.unresolved.retain(|&d| {
            self.pending
                .get((d - self.base) as usize)
                .and_then(|e| e.recovery)
                .is_some_and(|rc| rc.r.is_none())
        });
        if rap != RapTag::None {
            self.last_rap_at = Some(decode_idx);
        }
        self.examine();
        if rap != RapTag::None || self.unresolved.len() < unresolved {
            self.decide();
        }
    }

    /// Index (dans `pending`) de fin de la dernière coupe décidée.
    fn decided(&self) -> usize {
        self.cuts
            .back()
            .map_or(0, |&end| (end - self.base) as usize)
    }

    /// Plus grande coupe de `pending` après `from` qui passe la règle du préfixe L (par
    /// segment ; voir le module), calculée en entier : référence de l'examen incrémental.
    #[cfg(test)]
    fn cut_from(&self, from: usize) -> Option<usize> {
        let p = &self.pending;
        let last_rap = p.iter().rposition(PendingEntry::is_rap)?;
        if last_rap <= from {
            return None;
        }
        // Minimum des PTS de [k, fin du segment de k).
        let mut suffix_min = vec![i64::MAX; p.len() - from];
        let mut cur = i64::MAX;
        for i in (from..p.len()).rev() {
            if p.get(i + 1).is_some_and(|n| n.seg != p[i].seg) {
                cur = i64::MAX;
            }
            cur = cur.min(p[i].rec.pts_raw);
            suffix_min[i - from] = cur;
        }
        let mut prefix_max = match p.get(from) {
            Some(e) if e.seg == self.decided_seg => self.decided_max.unwrap_or(i64::MIN),
            _ => i64::MIN,
        };
        // [0, k) doit contenir R de chaque point de reprise de [0, k).
        let mut need = from;
        let mut best = None;
        for k in from..=last_rap {
            let seg_start = k > from && p[k].seg != p[k - 1].seg;
            if seg_start {
                prefix_max = i64::MIN;
            }
            // Un RAP qui ouvre un segment rend le segment précédent entièrement publiable.
            let later_rap = k < last_rap || seg_start;
            let below = prefix_max < suffix_min[k - from];
            if k > from && need <= k && p[k].is_rap() && later_rap && below {
                best = Some(k);
            }
            prefix_max = prefix_max.max(p[k].rec.pts_raw);
            if let Some(rc) = p[k].recovery {
                match rc.r {
                    Some(r) => {
                        let pos = (r - self.base) as usize;
                        need = need.max(if rc.closed { pos } else { pos + 1 });
                    }
                    None => break,
                }
            }
        }
        best
    }

    /// Coupe de la règle du préfixe, décidée à l'ajout d'un RAP ou à la résolution d'un point
    /// de reprise, jamais à la publication : les lots ne dépendent pas de la cadence.
    fn decide(&mut self) {
        let from = self.base + u32::try_from(self.decided()).unwrap_or(u32::MAX);
        while self.scan.cands.front().is_some_and(|c| c.k <= from) {
            self.scan.cands.pop_front();
        }
        // Seul le dernier candidat peut être le dernier RAP (sans RAP après lui).
        let last_rap = self.last_rap_at.unwrap_or(0);
        let best = self
            .scan
            .cands
            .iter()
            .rev()
            .take(2)
            .find(|c| c.k < last_rap || c.seg_start)
            .map(|c| (c.k - self.base) as usize);
        #[cfg(test)]
        if self.check_cuts {
            assert_eq!(best, self.cut_from(self.decided()), "coupe incrémentale");
        }
        if let Some(k) = best {
            self.mark(k);
        }
    }

    /// Retire les candidats que le PTS `pts` (segment `seg`) invalide.
    fn kill(&mut self, seg: u32, pts: i64) {
        while self
            .scan
            .cands
            .back()
            .is_some_and(|c| c.seg == seg && c.pm >= pts)
        {
            self.scan.cands.pop_back();
            #[cfg(test)]
            {
                self.scan_work += 1;
            }
        }
    }

    /// Examine les entrées ajoutées depuis le dernier examen, jusqu'à un point de reprise non
    /// résolu ; tant qu'il l'est, chaque nouvelle entrée ne fait que retirer des candidats.
    fn examine(&mut self) {
        if let Some(j) = self.scan.stalled {
            let rc = self
                .pending
                .get((j - self.base) as usize)
                .and_then(|e| e.recovery);
            let Some(need) = rc.and_then(|rc| rc.r.map(|r| if rc.closed { r } else { r + 1 }))
            else {
                if let Some((seg, pts)) = self.pending.last().map(|e| (e.seg, e.rec.pts_raw)) {
                    #[cfg(test)]
                    {
                        self.scan_work += 1;
                    }
                    self.kill(seg, pts);
                }
                return;
            };
            self.scan.need = self.scan.need.max(need);
            self.scan.stalled = None;
        }
        while self.scan.stalled.is_none() && self.scan.pos < self.added() {
            let i = self.scan.pos;
            let e = &self.pending[(i - self.base) as usize];
            let (seg, pts, rap, recovery) = (e.seg, e.rec.pts_raw, e.is_rap(), e.recovery);
            #[cfg(test)]
            {
                self.scan_work += 1;
            }
            let seg_start = self.scan.seg.is_some_and(|s| s != seg);
            if self.scan.seg != Some(seg) {
                self.scan.prefix_max = i64::MIN;
                self.scan.seg = Some(seg);
            }
            self.kill(seg, pts);
            if rap && self.scan.need <= i && self.scan.prefix_max < pts {
                self.scan.cands.push_back(Cand {
                    k: i,
                    pm: self.scan.prefix_max,
                    seg,
                    seg_start,
                });
            }
            self.scan.prefix_max = self.scan.prefix_max.max(pts);
            self.scan.pos = i + 1;
            if let Some(rc) = recovery {
                match rc.r {
                    Some(r) => {
                        self.scan.need = self.scan.need.max(if rc.closed { r } else { r + 1 });
                    }
                    None => self.scan.stalled = Some(i),
                }
            }
        }
    }

    /// Décide la coupe `k` (au-delà de `decided()`) de `pending`.
    fn mark(&mut self, k: usize) {
        // Tête, et perte qui la suit : juste avant la plus petite image de leur segment, dans l'ordre.
        let unplaced = |e: &&PendingEntry| e.rec.pts_raw == UNPLACED;
        let n = self.pending.iter().take_while(unplaced).count();
        let (heads, rest) = self.pending.split_at_mut(n);
        if let Some(seg) = heads.first().map(|e| e.seg) {
            let same = rest.iter().filter(|e| e.seg == seg);
            let mut key = same.map(|e| e.rec.pts_raw).min().unwrap_or(0);
            for head in heads.iter_mut().rev() {
                key = key.saturating_sub(1);
                (head.rec.pts_raw, head.rec.pts) = (key, key);
            }
        }
        let range = &self.pending[self.decided()..k];
        let Some(seg) = range.last().map(|e| e.seg) else {
            return;
        };
        let max = range
            .iter()
            .filter(|e| e.seg == seg)
            .map(|e| e.rec.pts_raw)
            .max();
        self.decided_max = if seg == self.decided_seg {
            self.decided_max.max(max)
        } else {
            max
        };
        self.decided_seg = seg;
        self.decided_bytes += range.iter().map(|e| u64::from(e.rec.size)).sum::<u64>();
        self.cuts
            .push_back(self.base + u32::try_from(k).unwrap_or(u32::MAX));
    }

    /// Reprend l'examen à zéro après une coupe qui n'est pas celle de la règle du préfixe
    /// (forcée, ou fin du flux) : les points de reprise d'avant la coupe ne comptent plus.
    fn rescan(&mut self) {
        let from = self.base + u32::try_from(self.decided()).unwrap_or(u32::MAX);
        self.scan = PrefixScan::at(from, self.decided_seg, self.decided_max);
        self.examine();
    }

    /// Publie les coupes décidées, chacune triée à part (un lot par coupe, mis bout à bout).
    fn ship(&mut self) -> Option<Batch> {
        let mut out: Option<Batch> = None;
        while let Some(end) = self.cuts.pop_front() {
            let Some(b) = self.take((end - self.base) as usize) else {
                continue;
            };
            out = Some(match out {
                None => b,
                Some(mut a) => {
                    a.records.extend(b.records);
                    a.by_pres.extend(b.by_pres);
                    a.segments.extend(b.segments);
                    a
                }
            });
        }
        out
    }

    /// Entrées à publier : les coupes décidées, ou tout (`all`, fin du flux).
    fn publish(&mut self, all: bool) -> Option<Batch> {
        if all && self.pending.len() > self.decided() {
            self.mark(self.pending.len());
            self.rescan();
        }
        self.ship()
    }

    /// Plafonds de l'attente (`MAX_PENDING` entrées ou `MAX_PENDING_BYTES`), comptés sur les
    /// entrées **non décidées** (après la dernière coupe décidée) : ce compte ne dépend que du
    /// flux, pas de ce que la publication périodique a déjà vidé.
    ///
    /// - Non décidées au plafond (flux sans RAP, point de reprise jamais résolu, entrée
    ///   hostile) : coupe forcée au dernier RAP non décidé s'il ramène l'attente non décidée
    ///   sous le seuil bas, à défaut toutes (`ts-index-forced-publish`), triée par (segment,
    ///   PTS du flux) comme tout lot (R23) ; publiée avec les coupes décidées qui la précèdent.
    /// - Sinon, attente totale au plafond (publication périodique en retard) : les coupes
    ///   décidées sont publiées, sans message.
    fn forced(&mut self, sink: &mut dyn MessageSink) -> Option<Batch> {
        let from = self.decided();
        let undecided = self.pending.len() - from;
        let undecided_bytes = self.pending_bytes - self.decided_bytes;
        if undecided >= MAX_PENDING || undecided_bytes >= MAX_PENDING_BYTES {
            // R16 : la coupe ramène l'attente non décidée sous le seuil bas (une coupe par
            // remplissage du plafond, pas une par AU).
            let at_rap = self.pending[from..]
                .iter()
                .rposition(PendingEntry::is_rap)
                .map(|k| from + k)
                .filter(|&k| k > from && self.drains(from, k));
            let k = at_rap.unwrap_or(self.pending.len());
            sink.push(
                Message::new(
                    &FORCED_PUBLISH,
                    Severity::Warning,
                    Family::Video,
                    SUB_FAMILY,
                )
                .param("pid", Param::Pid(self.pid))
                .param("count", Param::UInt((k - from) as u64))
                .pid(self.pid)
                .frame(self.base + u32::try_from(from).unwrap_or(u32::MAX)),
            );
            self.mark(k);
            self.rescan();
            return self.ship();
        }
        let full = self.pending.len() >= MAX_PENDING || self.pending_bytes >= MAX_PENDING_BYTES;
        if full { self.ship() } else { None }
    }

    /// Décider la coupe `k` ramène l'attente non décidée (après `from`) sous le seuil bas
    /// (moitié des plafonds, en entrées et en octets).
    fn drains(&self, from: usize, k: usize) -> bool {
        let taken: u64 = self.pending[from..k]
            .iter()
            .map(|e| u64::from(e.rec.size))
            .sum();
        self.pending.len() - k < MAX_PENDING / 2
            && self.pending_bytes - self.decided_bytes - taken < MAX_PENDING_BYTES / 2
    }

    /// PTS de l'index (R20) des entrées d'un lot, parcourues dans l'ordre de présentation
    /// `order` : décalage du segment, puis au moins le PTS précédent + 1.
    fn index_pts(&mut self, batch: &mut [PendingEntry], order: &[usize]) {
        for &i in order {
            let e = &mut batch[i];
            let offset = match self.offset {
                Some((seg, off)) if seg == e.seg => off,
                _ => {
                    // 1re image d'un segment : une durée d'image (lue avant le segment, jamais
                    // à la publication) après le dernier PTS publié.
                    let step = self.step_before(e.seg);
                    // Une image au PTS inconnu n'y ajoute rien.
                    let at = self.last_dated.map(|m| m.saturating_add(step));
                    let at = at.max(self.last_pts.map(|m| m.saturating_add(1)));
                    let off = at.map_or(0, |at| at.saturating_sub(e.rec.pts_raw));
                    self.offset = Some((e.seg, off));
                    off
                }
            };
            let pts = e.rec.pts_raw.saturating_add(offset);
            let pts = self.last_pts.map_or(pts, |m| pts.max(m.saturating_add(1)));
            e.rec.pts = pts;
            self.last_pts = Some(pts);
            if pts_source_of(e.rec.origins) != Some(StampSource::Unknown) {
                self.last_dated = Some(pts);
            }
        }
    }

    /// Segments touchés par un lot (PTS de l'index déjà fixés), parcouru en présentation
    /// (`order`) : les segments s'y suivent, chacun contigu. L'ancre d'un segment est sa 1re
    /// image en présentation, dont le PTS de l'index vaut exactement PTS du flux + décalage du
    /// segment (une durée d'image après le précédent, jamais relevé par R20) ; pour un segment qui
    /// continue, seule `hi` compte à la fusion.
    fn segments_of(batch: &[PendingEntry], order: &[usize], base: u32) -> Vec<Segment> {
        let mut out: Vec<Segment> = Vec::new();
        for &i in order {
            let e = &batch[i];
            match out.last_mut() {
                Some(s) if s.seg == e.seg => {
                    s.lo = s.lo.min(e.rec.pts);
                    s.hi = s.hi.max(e.rec.pts);
                    s.last_offset = s.last_offset.max(e.rec.end_packet);
                }
                _ => {
                    // 1re entrée du segment en ordre de décodage (segments contigus).
                    let first = batch.iter().position(|b| b.seg == e.seg).unwrap_or(i);
                    out.push(Segment {
                        seg: e.seg,
                        first_decode_idx: base + u32::try_from(first).unwrap_or(u32::MAX),
                        start_offset: batch[first].rec.start_packet,
                        anchor_raw33: u64::try_from(e.rec.pts_raw.rem_euclid(1 << 33)).unwrap_or(0),
                        anchor: e.rec.pts,
                        lo: e.rec.pts,
                        hi: e.rec.pts,
                        last_offset: e.rec.end_packet,
                    });
                }
            }
        }
        out
    }

    /// Écrit dans `rec` ce dont elle dépend et qui manque ou est abîmé ([`AuInfo::depends_on`]).
    fn depend(&mut self, rec: &mut Record, decode_idx: u32) {
        // HEVC : une image dite non référence peut servir aux sous-couches supérieures.
        let used = rec.origins & ORIGIN_REFERENCE != 0 || self.codec == Codec::Hevc;
        let harm = match rec.integrity() {
            Integrity::StartLost(_) => Harm::StartLost,
            Integrity::Damaged if used => Harm::Damaged,
            Integrity::Damaged | Integrity::Whole => Harm::None,
        };
        while self
            .absent
            .pop_front_if(|at| *at <= rec.start_packet)
            .is_some()
        {
            self.taint.absent(decode_idx);
        }
        let cause = self.taint.follow(&Picture {
            decode_idx,
            pres_idx: rec.pres_idx,
            rap: rec.rap_kind(),
            leading: rec.leading,
            harm,
        });
        // Le détail d'un début perdu est son compte.
        if harm != Harm::StartLost {
            rec.detail = dependence_code(cause);
        }
    }

    /// Publie les `k` premières entrées en attente : rang de présentation par (segment, PTS du
    /// flux), lot forcé compris (R23), puis PTS de l'index dans cet ordre (R20).
    fn take(&mut self, k: usize) -> Option<Batch> {
        if k == 0 {
            return None;
        }
        let mut batch: Vec<PendingEntry> = self.pending.drain(..k).collect();
        let mut order: Vec<usize> = (0..k).collect();
        order.sort_by_key(|&i| (batch[i].seg, batch[i].rec.pts_raw, i));
        let base = self.base;
        let to_u32 = |i: usize| base + u32::try_from(i).unwrap_or(u32::MAX);
        let mut by_pres = Vec::with_capacity(k);
        for (rank, &i) in order.iter().enumerate() {
            batch[i].rec.pres_idx = to_u32(rank);
            by_pres.push(to_u32(i));
        }
        self.index_pts(&mut batch, &order);
        let end = to_u32(k);
        for i in 0..k {
            if let Some(rc) = batch[i].recovery {
                let pres = batch[i].rec.pres_idx;
                let until = match rc.r {
                    // Plafond atteint : fenêtre non résolue, jamais un départ suffisant.
                    _ if rc.search.capped() => u32::MAX,
                    // Segments concaténés : les images des segments antérieurs occupent
                    // exactement les rangs [0, 1er index du segment suivant).
                    Some(r) if rc.closed => r,
                    Some(r) => batch
                        .get((r - base) as usize)
                        .map_or(end, |e| e.rec.pres_idx),
                    // Fin de flux sans R : non résolue.
                    None => u32::MAX,
                };
                batch[i].rec.pres_span = if until == u32::MAX {
                    u32::MAX
                } else {
                    until.saturating_sub(pres)
                };
            }
        }
        // Rangs et fenêtres de reprise sont fixés : les dépendances se lisent en ordre de décodage.
        for (e, decode_idx) in batch.iter_mut().zip(base..) {
            self.depend(&mut e.rec, decode_idx);
        }
        let bytes = batch.iter().map(|e| u64::from(e.rec.size)).sum::<u64>();
        // Toute entrée publiée a été décidée (coupe de `cuts`) : ses octets y sont comptés.
        debug_assert!(
            bytes <= self.decided_bytes,
            "{bytes} > {}",
            self.decided_bytes
        );
        self.pending_bytes -= bytes;
        self.decided_bytes = self.decided_bytes.saturating_sub(bytes);
        let segments = Self::segments_of(&batch, &order, base);
        self.base = end;
        self.unresolved.retain(|&d| d >= end);
        Some(Batch {
            records: batch.into_iter().map(|e| e.rec).collect(),
            by_pres,
            segments,
            skipped: std::mem::take(&mut self.skipped),
        })
    }
}

// ------------------------------------------------------------------ PES et AU d'un PID

/// Octets d'ES d'un paquet (table de correspondance).
#[derive(Debug, Clone, Copy)]
struct ChunkRec {
    es_start: u64,
    len: u64,
    pos: EsPos,
    packet_index: u64,
    /// Numéro du PES qui porte le chunk.
    pes: u64,
    /// Paquet qui porte les octets du chunk (offset de l'octet 0x47, numéro) : celui de `pos`,
    /// sauf quand l'en-tête PES couvrait plusieurs paquets (voir [`crate::pes`]).
    carrier: BytePos,
}

impl ChunkRec {
    /// Position de l'octet d'ES `off` (dans le chunk, ou juste après son dernier octet).
    fn at(&self, off: u64) -> Option<EsPos> {
        let n = u16::try_from(off.checked_sub(self.es_start)?).ok()?;
        Some(EsPos {
            packet_offset: self.pos.packet_offset,
            skip: self.pos.skip.checked_add(n)?,
        })
    }
}

/// Début de PES.
#[derive(Debug, Clone, Copy)]
struct PesRec {
    id: u64,
    es_start: u64,
    pts: Option<u64>,
    dts: Option<u64>,
    /// Présence des horodatages, `OWN_PES` compris (vaut pour la 1re AU du PES).
    stamps: StampFlags,
    packet_offset: u64,
    packet_index: u64,
    random_access: bool,
    /// Une AU commence déjà dans ce PES, ou une entrée au début perdu en a été tirée.
    taken: bool,
    /// 1re perte entre l'en-tête du PES et le PES suivant (paquets embrouillés exceptés).
    loss: Option<PesLoss>,
}

impl PesRec {
    /// Des octets y manquent, aucune AU n'y commence, et son PTS annonce une image.
    fn hides_a_picture(&self) -> bool {
        self.loss.is_some() && !self.taken && self.pts.is_some()
    }

    /// Où commence cette image : au 1er octet du PES, ou à la perte si des octets la précèdent (ils
    /// finissent l'image d'avant).
    fn hidden_start(&self) -> u64 {
        self.loss.map_or(self.es_start, |l| l.at.max(self.es_start))
    }
}

/// Perte dans un PES.
#[derive(Debug, Clone, Copy)]
struct PesLoss {
    /// Offset d'ES.
    at: u64,
    /// 1er paquet reçu sur le PID après elle.
    packet: u64,
    /// Paquets perdus dans tout le PES, au moins.
    packets: Option<u8>,
    /// Dernière perte du PES : offset d'ES, 1er paquet reçu après elle et son offset.
    last: (u64, u64, u64),
}

/// Trou : des octets perdus, ou illisibles.
#[derive(Debug, Clone, Copy)]
struct Gap {
    /// Offset d'ES.
    at: u64,
    /// 1er paquet reçu sur le PID après lui (`Cause::loss`).
    packet: u64,
    /// Offset de ce paquet.
    offset: u64,
    /// PES où il commence.
    pes: u64,
    /// Voir [`crate::pes::EsChunk::lost_packets`] et `scrambled`.
    packets: Option<u8>,
    scrambled: bool,
    /// Des paquets embrouillés en sont, avec ou sans perte.
    unreadable: bool,
}

/// Somme de deux nombres de paquets perdus, « au moins » ; `None` : inconnu.
fn at_least(a: Option<u8>, b: Option<u8>) -> Option<u8> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    }
}

/// Écart entre les PTS lus de deux AU.
fn pts_gap(a: &ResolvedAu, b: &ResolvedAu) -> Option<u64> {
    Some(wrap_diff(a.pts?, b.pts?).unsigned_abs())
}

/// `gap` est l'écart de deux champs d'une image, `field` étant un tel écart ou plus : moins d'une
/// fois et demie (l'arrondi à 90 kHz varie d'une unité), quand deux images sont au moins à deux fois.
fn is_field_gap(gap: u64, field: u64) -> bool {
    gap.saturating_mul(2) < field.saturating_mul(3)
}

/// Horodatages du PES `s`, tels que les a sa 1re AU.
fn stamps_of(s: &PesStart) -> StampFlags {
    [
        (s.pts.is_some(), StampFlags::PTS),
        (s.dts.is_some(), StampFlags::DTS),
        (s.forbidden_stamps, StampFlags::FORBIDDEN),
        (s.trick_mode, StampFlags::TRICK),
    ]
    .into_iter()
    .filter(|&(on, _)| on)
    .fold(StampFlags::OWN_PES, |acc, (_, flag)| acc.with(flag))
}

/// Indexation d'un PID vidéo.
struct Track {
    pid: u16,
    codec: Codec,
    asm: PesAssembler,
    /// Raison d'une tête (octets reçus avant le premier début de PES) ; `None` : ils sont ignorés, car la
    /// capture ne commence pas là (PID qui revient, vidéo apparue après une jonction déclarée).
    head: Option<LostWhy>,
    /// Paquet qui a fini la PMT par laquelle la vidéo est déclarée.
    pmt_packet: u64,
    framer: Box<dyn AuFramer>,
    es_total: u64,
    pes_seq: u64,
    chunks: VecDeque<ChunkRec>,
    pes: VecDeque<PesRec>,
    /// PES de `pes` qui cachent une image, `MAX_GAPS` au plus.
    hiding: usize,
    gaps: VecDeque<Gap>,
    out: Vec<AuBoundary>,
    /// Événements du découpeur, vidés après chaque `push` (tampon réutilisé).
    events: Vec<EsEvent>,
    /// Offset du paquet du dernier chunk poussé au découpeur (repli de `set_offset`).
    last_carrier: u64,
    /// Fin de la dernière AU émise.
    last_end: u64,
    /// Entre les AU résolues et les entrées : les images perdues s'y décident.
    gate: Gate,
    /// Ce que la porte rend (tampon réutilisé).
    passed: Vec<Item>,
    builder: EntryBuilder,
}

impl Track {
    fn new(pid: u16, codec: Codec, base: u32, last_pts: Option<i64>, syntax: SyntaxLevel) -> Self {
        Track {
            pid,
            codec,
            asm: PesAssembler::new(pid),
            head: None,
            pmt_packet: 0,
            framer: ma_es::framer_with(codec, FramerOptions { syntax }),
            es_total: 0,
            pes_seq: 0,
            chunks: VecDeque::new(),
            pes: VecDeque::new(),
            hiding: 0,
            gaps: VecDeque::new(),
            out: Vec::new(),
            events: Vec::new(),
            last_carrier: 0,
            last_end: 0,
            gate: Gate::new(0),
            passed: Vec::new(),
            builder: EntryBuilder::new(pid, codec, base, last_pts),
        }
    }

    fn push(&mut self, pkt: &ScannedPacket<'_>, sink: &mut dyn MessageSink) {
        let Some(c) = self.asm.push(pkt, sink) else {
            return;
        };
        if c.pes_start.is_some()
            && let Some((head, tail)) = self.asm.head()
            && let Some(why) = self.head
        {
            let real = c.gap_before && !c.scrambled;
            self.gate.cut_head(CutHead {
                why,
                head,
                unreadable: c.unreadable,
                loss: real.then(|| HeadLoss {
                    offset: c.loss_offset.unwrap_or(pkt.offset),
                    packet: c.loss_packet.unwrap_or(pkt.index),
                    packets: c.lost_packets,
                    tail,
                }),
            });
        }
        if c.gap_before {
            self.gap(&c, pkt.index);
        }
        if let Some(s) = c.pes_start {
            let rec = PesRec {
                id: self.pes_seq,
                es_start: self.es_total,
                pts: s.pts,
                dts: s.dts,
                stamps: stamps_of(&s),
                packet_offset: s.packet_offset,
                packet_index: s.packet_index,
                random_access: s.random_access,
                taken: false,
                loss: None,
            };
            if s.pts.is_some() {
                self.framer.pes_start();
            }
            match self.pes.back_mut() {
                // PES précédent sans aucun octet d'ES : remplacé (même numéro), sauf si une perte
                // y cache une image.
                Some(last) if last.es_start == self.es_total && !last.hides_a_picture() => {
                    *last = PesRec { id: last.id, ..rec }
                }
                _ => {
                    self.pes_seq += 1;
                    self.pes.push_back(PesRec {
                        id: self.pes_seq,
                        ..rec
                    });
                }
            }
        }
        if !c.data.is_empty() {
            // Ancrage au paquet du PUSI quand l'en-tête PES couvrait plusieurs paquets.
            let packet_index = match c.pes_start {
                Some(s) if c.pos.packet_offset != pkt.offset => s.packet_index,
                _ => pkt.index,
            };
            let len = c.data.len() as u64;
            self.chunks.push_back(ChunkRec {
                es_start: self.es_total,
                len,
                pos: c.pos,
                packet_index,
                pes: self.pes_seq,
                carrier: BytePos {
                    offset: pkt.offset,
                    packet: Some(pkt.index),
                },
            });
            self.last_carrier = pkt.offset;
            self.framer.push(c.data, &mut self.out);
            self.es_total += len;
            // Événements avant les frontières : ceux d'une AU rendue par ce `push` lui sont
            // rattachés à son ajout (`drain`) ; la borne de la file ne s'applique qu'ensuite.
            // Les messages chassés par la borne partent avec ceux du même paquet
            // (`take_syntax`, juste après ce `push`), après les messages rattachés : même ordre
            // que l'ES brut (`add_aus`, `bound`, puis `drain_syntax`).
            self.take_events();
            self.drain(sink);
            // Les événements des AU retenues partiraient sans leur image : la porte rend d'abord ce
            // qu'elle a.
            if !self.gate.is_empty() && self.builder.events.over() {
                self.gate.flush(false, &mut self.passed);
                self.deliver(sink);
            }
            let added = self.builder.added();
            self.builder.events.bound(added);
        }
        self.prune();
    }

    /// AU suivante du flux : par la porte, puis dans l'index.
    fn add(&mut self, au: ResolvedAu, sink: &mut dyn MessageSink) {
        self.gate.push(au, &mut self.passed);
        self.deliver(sink);
    }

    /// Signal ou AU écartée, à sa place parmi les AU que la porte retient.
    fn pass(&mut self, item: Item, sink: &mut dyn MessageSink) {
        self.gate.pass(item, &mut self.passed);
        self.deliver(sink);
    }

    /// Verse dans l'index ce que la porte a rendu.
    fn deliver(&mut self, sink: &mut dyn MessageSink) {
        for item in self.passed.drain(..) {
            match item {
                Item::Au(au) => self.builder.push(au, sink),
                Item::Lost(lost) => self.builder.lost(&lost, sink),
                Item::Head(head) => self.builder.head(&head, sink),
                Item::Skip(at) => self.builder.skip(at),
                Item::Discontinuity(at) => {
                    self.builder.discontinuity.get_or_insert(at);
                }
                Item::Declared(at, absent) => self.builder.declare(at, absent),
                Item::Soft(at) => self.builder.soft(at),
            }
        }
    }

    /// Trou devant le chunk `c`, rendu par le paquet `index`.
    ///
    /// R12 : les octets continuent, l'AU qui chevauche le trou est marquée `damaged`. Des trous
    /// successifs sans octet entre eux n'en font qu'un. Paquet de la cause : le 1er reçu sur le PID
    /// après la perte (`EsChunk::loss_packet`), qui peut ne porter aucun octet d'ES.
    fn gap(&mut self, c: &EsChunk<'_>, index: u64) {
        let gap = Gap {
            at: self.es_total,
            packet: c.loss_packet.unwrap_or(index),
            offset: c.loss_offset.unwrap_or(c.pos.packet_offset),
            pes: self.pes_seq,
            packets: c.lost_packets,
            scrambled: c.scrambled,
            unreadable: c.unreadable,
        };
        match self.gaps.back_mut() {
            Some(g) if g.at == gap.at => {
                g.packets = at_least(g.packets, gap.packets);
                g.scrambled &= gap.scrambled;
                g.unreadable |= gap.unreadable;
            }
            _ => self.gaps.push_back(gap),
        }
        if gap.scrambled {
            return;
        }
        self.framer.lose();
        // Entrée hostile : au-delà de `MAX_GAPS` images cachées à la fois, les suivantes ne sont pas
        // gardées ; la fin d'une seule AU les rendrait toutes d'un coup.
        if let Some(p) = self.pes.back_mut() {
            if !p.hides_a_picture() && !p.taken && p.pts.is_some() {
                if self.hiding == MAX_GAPS {
                    return;
                }
                self.hiding += 1;
            }
            let loss = p.loss.get_or_insert(PesLoss {
                at: gap.at,
                packet: gap.packet,
                packets: None,
                last: (gap.at, gap.packet, gap.offset),
            });
            loss.last = (gap.at, gap.packet, gap.offset);
            loss.packets = at_least(loss.packets, gap.packets);
        }
    }

    /// Tailles internes : chunks, PES, trous, entrées en attente, points de reprise.
    #[cfg(test)]
    fn sizes(&self) -> [usize; 5] {
        [
            self.chunks.len(),
            self.pes.len(),
            self.gaps.len(),
            self.builder.pending.len(),
            self.builder.unresolved.len(),
        ]
    }

    fn finish(&mut self, sink: &mut dyn MessageSink) {
        self.framer.finish(&mut self.out);
        self.take_events();
        self.drain(sink);
        // Aucune AU n'a pu les révéler : flux sans une seule image lue.
        let alone: Vec<PesRec> = self
            .pes
            .iter()
            .copied()
            .filter(PesRec::hides_a_picture)
            .collect();
        self.hidden(&alone, self.es_total, sink);
        self.gate.flush(true, &mut self.passed);
        self.deliver(sink);
        self.builder.flush(sink);
        let added = self.builder.added();
        self.builder.events.finish(added);
        self.builder
            .events
            .report_lost(self.framer.dropped_events());
    }

    /// Vide la file d'événements du découpeur (contrat de `AuFramer::events` : après chaque
    /// `push` et après `finish`) dans celle de la piste, positions résolues tant que les chunks
    /// qui les portent sont connus.
    fn take_events(&mut self) {
        let mut events = std::mem::take(&mut self.events);
        self.framer.events(&mut events);
        // Des événements retenus avant la 1re tranche d'une AU peuvent déborder la file du
        // découpeur quel que soit le découpage des `push` : leur nombre est rendu en fin de
        // piste (`syn-events-lost`).
        for ev in events.drain(..) {
            match ev {
                EsEvent::Fault(f) => {
                    let at = self.byte_pos(f.es_offset + u64::from(f.stream_byte));
                    self.builder.events.push_fault(f, at);
                }
                EsEvent::ParamSet(e) => {
                    let offset = self.set_offset(e.es_offset);
                    self.builder.events.push_set(e, offset);
                }
            }
        }
        self.events = events;
    }

    /// Paquet qui porte l'octet d'ES `off`.
    fn byte_pos(&self, off: u64) -> Option<BytePos> {
        self.chunk_at(off).map(|c| c.carrier)
    }

    /// Offset (octet 0x47) du paquet d'un jeu de paramètres, toujours renseigné en base. Le jeu
    /// vient d'être lu : ses octets sont dans des chunks encore gardés (purgés seulement une fois
    /// leur AU émise). À défaut, le plus ancien paquet encore connu, la position connue la plus
    /// proche (au plus tard que le jeu) ; jamais une valeur inventée.
    fn set_offset(&self, off: u64) -> u64 {
        self.byte_pos(off)
            .or_else(|| self.chunks.front().map(|c| c.carrier))
            .map_or(self.last_carrier, |p| p.offset)
    }

    /// Messages de syntaxe et lignes `param_sets` prêts.
    fn take_syntax(&mut self, msgs: &mut Vec<Message>, rows: &mut Vec<ParamSetRow>) {
        if self.builder.events.has_output() {
            msgs.extend(self.builder.events.take_messages());
            rows.extend(self.builder.events.take_rows());
        }
    }

    fn drain(&mut self, sink: &mut dyn MessageSink) {
        if self.out.is_empty() {
            return;
        }
        let out = std::mem::take(&mut self.out);
        for b in &out {
            if self.hiding > 0 {
                self.reveal(b, sink);
            } else if let Some(au) = self.resolve(b, None, sink) {
                self.add(au, sink);
            }
            self.last_end = self.last_end.max(b.end);
        }
        self.out = out;
        self.out.clear();
    }

    /// Ajoute l'AU `b`, et les images dont seul le PES dit l'existence (« Début perdu » du module) :
    /// avant elle s'il n'y a pas encore d'AU, sinon à la fin de ses octets, qui leur reviennent.
    fn reveal(&mut self, b: &AuBoundary, sink: &mut dyn MessageSink) {
        let mark = (b.start + 2).min(b.end.saturating_sub(1));
        let Some(owner) = self.chunk_at(mark).map(|c| c.pes) else {
            if let Some(au) = self.resolve(b, None, sink) {
                self.add(au, sink);
            }
            return;
        };
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for i in 0..self.pes.len() {
            // Un PES est jugé quand aucune AU ne peut plus y commencer : la suivante, qui commence à
            // `b.end` au plus tôt, est au PES d'après (même octet repère que `locate`).
            let next = self.pes.get(i + 1).map_or(self.es_total, |p| p.es_start);
            let over = next <= b.end + 2;
            let p = &mut self.pes[i];
            if p.id == owner || !over || !p.hides_a_picture() {
                continue;
            }
            p.taken = true;
            self.hiding -= 1;
            if p.id < owner {
                before.push(*p);
            } else {
                after.push(*p);
            }
        }
        self.hidden(&before, b.start, sink);
        let kept = AuBoundary {
            end: after
                .first()
                .map_or(b.end, |p| p.hidden_start().clamp(b.start, b.end)),
            ..*b
        };
        if let Some(au) = self.resolve(&kept, after.first(), sink) {
            self.add(au, sink);
        }
        self.hidden(&after, b.end, sink);
    }

    /// Ajoute une entrée au début perdu par PES de `list` ; les octets de la dernière finissent à
    /// `end`.
    fn hidden(&mut self, list: &[PesRec], end: u64, sink: &mut dyn MessageSink) {
        for (i, p) in list.iter().enumerate() {
            let to = list.get(i + 1).map_or(end, |n| n.hidden_start().min(end));
            let from = p.hidden_start().min(to);
            let au = self.hidden_au(p, from, to);
            self.add(au, sink);
        }
    }

    /// Image annoncée par le PES `p`, dont `from..to` est ce qui est reçu. Sans octet, ou trop
    /// grande : une position vide au paquet qui ouvre le PES.
    fn hidden_au(&self, p: &PesRec, from: u64, to: u64) -> ResolvedAu {
        let at = EsPos {
            packet_offset: p.packet_offset,
            skip: 0,
        };
        let bytes = (from < to && to - from <= MAX_AU_BYTES as u64)
            .then(|| {
                let (first, last) = (self.chunk_at(from)?, self.chunk_at(to - 1)?);
                let span = (first.at(from)?, last.at(to)?);
                let end = last.carrier.packet.unwrap_or(last.packet_index);
                Some((span, (first.packet_index, end)))
            })
            .flatten();
        let ((start, end), (packet_index, last_packet)) =
            bytes.unwrap_or(((at, at), (p.packet_index, p.packet_index)));
        ResolvedAu {
            es_start: if bytes.is_some() { from } else { to },
            es_end: to,
            start,
            end,
            packet_index,
            last_packet,
            pes_packet: p.packet_offset,
            pts: p.pts,
            dts: p.dts,
            stamps: p.stamps,
            random_access: Some(p.random_access),
            loss: p.loss.map(|l| l.packet),
            start_lost: Some(LostWhy::SliceStart),
            lost_packets: p.loss.and_then(|l| l.packets),
            hole: p.loss.map(|l| {
                let (at, packet, offset) = l.last;
                let bounds = (from, to, start, p.packet_index);
                self.hole((at.clamp(from, to), packet, offset), bounds, false)
            }),
            unreadable: self
                .gaps
                .iter()
                .any(|g| g.unreadable && g.at >= from && g.at <= to),
            alone: false,
            first_cut: None,
            meta: AuMeta::default(),
        }
    }

    fn chunk_at(&self, off: u64) -> Option<&ChunkRec> {
        let i = self.chunks.partition_point(|c| c.es_start + c.len <= off);
        self.chunks.get(i).filter(|c| c.es_start <= off)
    }

    /// Positions, PTS et dégâts d'une frontière d'AU ; `None`, avec un message, si l'AU dépasse
    /// `MAX_AU_BYTES` (`ts-au-too-large`) ou si sa position ou son PES n'est plus connu
    /// (`ts-au-unresolved` : frontière vide, chunks ou PES déjà oubliés). `next` : voir `locate`.
    fn resolve(
        &mut self,
        b: &AuBoundary,
        next: Option<&PesRec>,
        sink: &mut dyn MessageSink,
    ) -> Option<ResolvedAu> {
        let size = b.end.saturating_sub(b.start);
        let def = if size > MAX_AU_BYTES as u64 {
            &AU_TOO_LARGE
        } else if let Some(au) = self.locate(b, next) {
            return Some(au);
        } else {
            &AU_UNRESOLVED
        };
        let mut m = Message::new(def, Severity::Warning, Family::Video, SUB_FAMILY)
            .param("pid", Param::Pid(self.pid))
            .pid(self.pid);
        if def.id == AU_TOO_LARGE.id {
            m = m.param("size", Param::UInt(size));
        }
        let at = self.chunk_at(b.start).map(|c| c.pos.packet_offset);
        if let Some(at) = at {
            m = m.at(at);
        }
        sink.push(m);
        // Position oubliée : la fin de l'entrée d'avant, entre elle et la suivante.
        self.pass(Item::Skip(at), sink);
        None
    }

    /// Positions, PTS et dégâts d'une AU de taille admise ; `None` si elle ne peut être située.
    /// `next` : PES dont l'image, au début perdu, suit l'AU.
    fn locate(&mut self, b: &AuBoundary, next: Option<&PesRec>) -> Option<ResolvedAu> {
        if b.end <= b.start {
            return None;
        }
        let first = *self.chunk_at(b.start)?;
        let last = *self.chunk_at(b.end - 1)?;
        let start = first.at(b.start)?;
        let end = last.at(b.end)?;
        // Trou après le 1er octet et au plus à la fin : la fin de l'AU (dernier paquet d'un
        // PES perdu, PES sauté) compte ; un trou juste avant son début, non, ni celui qui suit
        // l'en-tête de `next`, quand l'AU finit avec le PES d'avant.
        let own = |g: &Gap| next.is_none_or(|n| b.end != n.es_start || g.pes < n.id);
        let (mut loss, mut real, mut lost_packets) = (None, None, None);
        let mut unreadable = false;
        for g in &self.gaps {
            if g.at > b.start && (g.at < b.end || (g.at == b.end && own(g))) {
                loss = loss.or(Some(g.packet));
                unreadable |= g.unreadable;
                if !g.scrambled {
                    real = Some((g.at, g.packet, g.offset));
                    lost_packets = at_least(lost_packets, g.packets);
                }
            }
        }
        // Le PES de l'AU est celui qui porte l'octet `b.start + 2` (le `01` d'un code de début de
        // 3 octets, le dernier `00` avant le `01` d'un code de 4 octets) : le `zero_byte` d'un
        // code de 4 octets (H.264, HEVC) peut être le dernier octet du PES précédent. En MPEG-2, l'AU commence à
        // `00 00 01` (ma-es laisse les zéros qui précèdent à l'image précédente).
        let mark = (b.start + 2).min(b.end - 1);
        let owner = self.chunk_at(mark).map_or(first.pes, |c| c.pes);
        let front = self.pes.front().map_or(0, |p| p.id);
        let i = usize::try_from(owner.checked_sub(front)?).ok()?;
        let pes = self.pes.get_mut(i)?;
        let mut timing = (None, None, None);
        // Le mode « trick » vaut pour toutes les images du PES, les horodatages pour la 1re.
        let mut stamps = if pes.stamps.trick() {
            StampFlags::TRICK
        } else {
            StampFlags::NONE
        };
        if !pes.taken {
            self.hiding -= usize::from(pes.hides_a_picture());
            pes.taken = true;
            let (from, to) = (pes.es_start, mark);
            if !self.gaps.iter().any(|g| g.at > from && g.at <= to) {
                timing = (pes.pts, pes.dts, Some(pes.random_access));
                stamps = pes.stamps;
            }
        }
        let pes_packet = pes.packet_offset;
        let hole = real.map(|loss| {
            let bounds = (b.start, b.end, start, first.packet_index);
            self.hole(loss, bounds, b.start_read && b.read_at < loss.0)
        });
        Some(ResolvedAu {
            es_start: b.start,
            es_end: b.end,
            start,
            end,
            packet_index: first.packet_index,
            last_packet: last.carrier.packet.unwrap_or(last.packet_index),
            pes_packet,
            pts: timing.0,
            dts: timing.1,
            stamps,
            random_access: timing.2,
            loss,
            start_lost: (real.is_some() && !b.start_read).then_some(LostWhy::SliceStart),
            lost_packets,
            hole,
            unreadable,
            alone: false,
            first_cut: None,
            meta: b.meta,
        })
    }

    /// Perte (offset d'ES, 1er paquet reçu après elle, son offset) dans l'AU `from..to`, qui commence à
    /// `start` dans le paquet `packet`.
    fn hole(
        &self,
        (at, after, offset): (u64, u64, u64),
        (from, to, start, packet): (u64, u64, EsPos, u64),
        start_read: bool,
    ) -> Hole {
        let kept = (at > from).then(|| self.chunk_at(at - 1)).flatten();
        let (end, last_packet) = kept
            .and_then(|c| Some((c.at(at)?, c.carrier.packet.unwrap_or(c.packet_index))))
            .unwrap_or((start, packet));
        let tail = (at < to).then(|| self.chunk_at(at)).flatten();
        Hole {
            soft: false,
            at,
            packet: after,
            offset,
            end,
            last_packet,
            tail: tail.and_then(|c| Some((c.at(at)?, c.packet_index))),
            start_read,
        }
    }

    /// Oublie les chunks, PES et trous qu'aucune AU à venir ne peut référencer.
    fn prune(&mut self) {
        while let Some(c) = self.chunks.front() {
            let used = c.es_start + c.len <= self.last_end;
            let too_old =
                self.es_total - c.es_start > CHUNK_WINDOW || self.chunks.len() > MAX_CHUNKS;
            if !used && !too_old {
                break;
            }
            self.chunks.pop_front();
        }
        let keep_pes = self.chunks.front().map_or(self.pes_seq, |c| c.pes);
        while let Some(p) = self.pes.front() {
            let hides = p.hides_a_picture();
            if (p.id >= keep_pes || hides) && self.pes.len() <= MAX_CHUNKS + 1 {
                break;
            }
            self.hiding -= usize::from(hides);
            self.pes.pop_front();
        }
        let floor = self
            .pes
            .front()
            .map_or(self.es_total, |p| p.es_start)
            .min(self.chunks.front().map_or(self.es_total, |c| c.es_start));
        while self
            .gaps
            .front()
            .is_some_and(|g| g.at < floor || self.gaps.len() > MAX_GAPS)
        {
            self.gaps.pop_front();
        }
    }
}

// ------------------------------------------------------------------ indexeur

/// PCR d'un PID de PCR, en attente d'envoi à la base.
struct PcrTrack {
    unwrap: TsUnwrapper,
    buf: Vec<PcrRow>,
    /// PID vidéo des programmes dont c'est le PID de PCR.
    videos: Vec<u16>,
    /// Programmes dont c'est le PID de PCR.
    programs: Vec<u16>,
    /// Une discontinuité déclarée attend le PCR suivant de ce PID : il amorce la nouvelle base
    /// sans rien ouvrir d'autre, même s'il porte `discontinuity_indicator`.
    declared: bool,
    /// Un paquet sans PCR du PID a porté `discontinuity_indicator` depuis le dernier PCR : le suivant
    /// est dans une nouvelle base ([`PcrRow::discontinuity`]).
    announced: bool,
}

/// Lot publié en mémoire, à envoyer à l'écrivain hors du verrou : (PID, 1re entrée, lignes).
type Outgoing = (u16, u32, Vec<u8>);

/// Ce qui est reçu avant que les PMT disent quels PID sont des vidéos : des comptes par PID, sans rien
/// garder des paquets.
struct BeforePmt {
    /// Par PID : débuts de PES et paquets à charge utile, ni embrouillés ni en erreur.
    seen: Vec<(u32, u32)>,
    /// Une PMT annoncée par la PAT manque, ou la PAT.
    counting: bool,
    /// Le compte n'a jamais cessé depuis le 1er paquet.
    whole: bool,
    /// Programmes dont une PMT a été reçue.
    programs: BTreeSet<u16>,
    /// Vidéos que la dernière PMT déclare, pas encore dites.
    declared: Vec<u16>,
}

/// Une PMT reçue avant ce délai (0,5 s, en ticks de 27 MHz) après le début du fichier ouvre une capture
/// ordinaire : décision du porteur, 2026-12-30.
const NEAR_PMT: u128 = 27_000_000 / 2;

/// Horloge suivie depuis le début du fichier.
#[derive(Clone, Copy)]
struct Clock {
    /// Offset et ticks du 1er PCR.
    first: (u64, u64),
    /// Ticks du dernier.
    last: u64,
}

/// Temps passé entre le début du fichier et la PMT qui déclare une vidéo, d'après les PCR de son programme :
/// le 1er du fichier et le 1er reçu après cette PMT, au débit moyen entre les deux.
#[derive(Default)]
struct StartClock {
    /// Offset du 1er paquet.
    start: Option<u64>,
    /// Horloge de chaque PID ; `None` : elle a changé de base ou reculé depuis le début.
    clocks: BTreeMap<u16, Option<Clock>>,
    /// Vidéos dont la PMT n'est pas encore datée : leur PID, celui de leur PCR, l'offset de la PMT.
    waiting: Vec<(u16, u16, u64)>,
}

impl StartClock {
    /// Paquet du flux ; rend les vidéos dont il date la PMT, et si elle arrive avant [`NEAR_PMT`].
    /// `counting` : une PMT manque encore.
    fn see(&mut self, p: &ScannedPacket<'_>, counting: bool) -> Vec<(u16, bool)> {
        let start = *self.start.get_or_insert(p.offset);
        if !counting && self.waiting.is_empty() {
            return Vec::new();
        }
        let Some(af) = p.packet.adaptation else {
            return Vec::new();
        };
        let pid = p.packet.header.pid;
        let known = self.clocks.contains_key(&pid);
        // Annoncée par ce PCR (sauf le 1er, qui n'a rien avant lui) ou par un paquet qui n'en porte pas.
        if af.discontinuity && (known || af.pcr.is_none()) {
            self.clocks.insert(pid, None);
        }
        let Some(pcr) = af.pcr else {
            return Vec::new();
        };
        let at = (p.offset, pcr.ticks() % PCR_WRAP);
        let clock = self.clocks.entry(pid).or_insert(Some(Clock {
            first: at,
            last: at.1,
        }));
        // Recul non déclaré. Un saut en avant allonge le délai : il ne peut pas faire dire « aussitôt ».
        if clock.is_some_and(|c| (at.1 + PCR_WRAP - c.last) % PCR_WRAP > PCR_WRAP / 2) {
            *clock = None;
        }
        let first = clock.as_mut().map(|c| {
            c.last = at.1;
            c.first
        });
        let mut out = Vec::new();
        self.waiting.retain(|&(video, clock, pmt)| {
            // Un seul PCR ne dit pas de débit : attendre le suivant.
            if clock != pid || (first.is_some() && !known) {
                return true;
            }
            let near = first.is_some_and(|(from, ticks)| {
                let bytes = u128::from(p.offset - from);
                let elapsed = u128::from((at.1 + PCR_WRAP - ticks) % PCR_WRAP);
                elapsed > 0 && u128::from(pmt - start) * elapsed < NEAR_PMT * bytes
            });
            out.push((video, near));
            false
        });
        out
    }

    /// La vidéo `video` vient d'être déclarée par une PMT finie à l'offset `pmt` ; rend si un PCR peut la dater.
    fn declare(&mut self, structure: &TsStructure, video: u16, pmt: u64) -> bool {
        let of = |p: &&Program| p.streams.iter().any(|s| s.pid == video);
        let clock = structure.programs.iter().filter(of).find_map(|p| p.pcr_pid);
        self.waiting.extend(clock.map(|c| (video, c, pmt)));
        clock.is_some()
    }

    /// Raison d'une image coupée en tête de la piste `t` ([`BeforePmt::declare`]), sauf après une jonction
    /// déclarée (`junctions`), où ce n'est pas la capture qui commence ; la première PMT du programme, finie à
    /// l'offset `pmt` par le paquet `packet`, est à dater.
    fn head(
        &mut self,
        t: &mut Track,
        (why, junctions): ((LostWhy, bool), u32),
        structure: &TsStructure,
        (pmt, packet): (u64, u64),
    ) {
        t.pmt_packet = packet;
        let head = (junctions == 0).then_some(why);
        t.head = head.map(|h| h.0);
        if head == Some((LostWhy::BeforePmt, true)) && self.declare(structure, t.pid, pmt) {
            t.gate.date_pmt();
        }
    }

    /// Jonction déclarée : aucun PCR d'après ne dit plus rien du début. Rend les vidéos qui attendaient.
    fn junction(&mut self) -> Vec<u16> {
        for clock in self.clocks.values_mut() {
            *clock = None;
        }
        self.waiting.drain(..).map(|w| w.0).collect()
    }
}

impl BeforePmt {
    fn new() -> Self {
        BeforePmt {
            seen: vec![(0, 0); PID_COUNT],
            counting: true,
            whole: true,
            programs: BTreeSet::new(),
            declared: Vec::new(),
        }
    }

    /// Paquet d'un PID qui n'est pas une vidéo indexée ; `last_cc` : compteur du paquet d'avant.
    fn see(&mut self, p: &ScannedPacket<'_>, last_cc: u8) {
        let h = &p.packet.header;
        if h.tei || h.scrambling != 0 || p.packet.payload.is_empty() || h.cc == last_cc {
            return;
        }
        let (starts, packets) = &mut self.seen[usize::from(h.pid)];
        *packets = packets.saturating_add(1);
        if h.pusi && p.packet.payload.starts_with(&[0, 0, 1]) {
            *starts = starts.saturating_add(1);
        }
    }

    /// La vidéo `pid` vient d'être déclarée. Raison d'une image coupée en tête : son début a pu être reçu
    /// sans être lu, sinon il précède le fichier.
    /// Avec, si cette PMT est la première du programme : elle peut être une table reçue aussitôt après le début.
    fn declare(&mut self, structure: &TsStructure, pid: u16) -> (LostWhy, bool) {
        self.declared.push(pid);
        let mut declaring = structure
            .programs
            .iter()
            .filter(|p| p.streams.iter().any(|s| s.pid == pid));
        let started = self.seen[usize::from(pid)].0 > 0;
        let added = !self.whole || declaring.all(|p| self.programs.contains(&p.number));
        let why = if started || added {
            LostWhy::BeforePmt
        } else {
            LostWhy::CaptureStart
        };
        (why, !added)
    }

    /// Dit les images reçues avant la PMT, à l'offset `offset`, qui vient de déclarer leur vidéo.
    fn report(&mut self, offset: u64, sink: &mut dyn MessageSink) {
        for pid in self.declared.drain(..) {
            let (pictures, packets) = self.seen[usize::from(pid)];
            if pictures == 0 {
                continue;
            }
            sink.push(
                Message::new(
                    &PICTURES_BEFORE_PMT,
                    Severity::Info,
                    Family::Video,
                    SUB_FAMILY,
                )
                .param("pid", Param::Pid(pid))
                .param("pictures", Param::UInt(u64::from(pictures)))
                .param("packets", Param::UInt(u64::from(packets)))
                .at(offset)
                .pid(pid),
            );
        }
    }

    /// La structure a changé, et les vidéos qu'elle déclare sont suivies.
    fn follow(&mut self, structure: &StructureBuilder) {
        self.programs.extend(structure.with_pmt());
        self.counting = self.programs.is_empty() || !structure.complete();
        self.whole &= self.counting;
    }
}

struct Indexer<'o> {
    out: &'o TsIndex,
    structure: StructureBuilder,
    generation: u32,
    /// PID → 1 + position dans `tracks` ; 0 : non indexé.
    slot: Vec<u16>,
    /// Même ordre que `Shared::videos` ; `None` : PID retiré (index figé).
    tracks: Vec<Option<Track>>,
    pcr_slot: Vec<bool>,
    pcr: BTreeMap<u16, PcrTrack>,
    /// Époques PCR des programmes (publiées par différence).
    epochs: Epochs,
    /// Horloge des PCR : son débit médian borne l'écart de multiplexage de l'alignement.
    clock: ArrivalClock,
    /// Unités des autres pistes.
    units: Units,
    syntax: SyntaxLevel,
    /// Par piste (ordre de `tracks`) : 1er numéro d'ordre de jeu libre, gardé quand la piste
    /// est figée (un PID qui revient continue la numérotation).
    serials: Vec<u32>,
    /// Par piste : durée d'image lue avant que la piste soit figée (reprise d'un PID revenu).
    frame_steps: Vec<Option<i64>>,
    /// Par piste : images perdues ajoutées avant que la piste soit figée (`MAX_LOST_PICTURES`).
    lost_added: Vec<u32>,
    before_pmt: BeforePmt,
    start_clock: StartClock,
    /// Messages de syntaxe prêts, à verser dans le puits de l'analyse `Syntax`.
    syntax_msgs: Vec<Message>,
    /// Lignes `param_sets` prêtes, envoyées avant toute image (D3 : avant les lots qui les
    /// citent).
    rows: Vec<ParamSetRow>,
    /// Pertes de paquets, tous PID.
    losses: LossTracker,
    /// Par PID : compteur de continuité du dernier paquet lu ; [`NO_CC`] pour un PID jamais vu.
    last_cc: Vec<u8>,
    /// Discontinuités déclarées hors bande (`IndexOptions::discontinuities`).
    disc: DiscCursor,
    /// Discontinuités déclarées atteintes, et par PID celles déjà vues par un de ses paquets :
    /// le 1er paquet de chaque PID qui suit une jonction est lu avec `discontinuity_indicator`
    /// (sections : aucun trou de compteur signalé), les assembleurs de PES repartent à neuf
    /// (`PesAssembler::junction`). O(1) par paquet.
    declared: u32,
    /// Valeur de `declared` à la dernière qui suit un segment perdu.
    declared_lost: u32,
    pid_declared: Vec<u32>,
    /// Limites reconstituées (`IndexOptions::soft_boundaries`), prochaine à atteindre, nombre
    /// atteint, et par PID le nombre vu par son dernier paquet.
    soft: Arc<[u64]>,
    soft_next: usize,
    soft_reached: u32,
    pid_soft: Vec<u32>,
}

/// Puits du 1er paquet d'un PID après une limite reconstituée : son `ts-cc-gap` est marqué
/// `reconstructed` ([`Message::at_soft_boundary`]).
struct SoftSink<'s> {
    inner: &'s mut dyn MessageSink,
    pid: u16,
}

impl MessageSink for SoftSink<'_> {
    fn push(&mut self, m: Message) {
        if m.id == CC_GAP.id && m.pid == Some(self.pid) {
            self.inner.push(m.at_soft_boundary());
        } else {
            self.inner.push(m);
        }
    }
}

/// Note le PID du PCR du programme (le 1er qui la déclare) de chaque vidéo analysée, s'il change.
fn follow_pcr_pids(
    known: &mut BTreeMap<u16, Vec<(u64, Option<u16>)>>,
    structure: &TsStructure,
    offset: u64,
) {
    let mut done = BTreeSet::new();
    for prog in &structure.programs {
        for es in prog.streams.iter().filter(|e| e.analysed) {
            if !done.insert(es.pid) {
                continue;
            }
            let list = known.entry(es.pid).or_default();
            if list.last().is_some_and(|l| l.1 == prog.pcr_pid) || list.len() == MAX_PCR_PIDS {
                continue;
            }
            let capped = list.len() + 1 == MAX_PCR_PIDS;
            list.push((offset, prog.pcr_pid.filter(|_| !capped)));
        }
    }
}

/// `Indexer::last_cc` d'un PID jamais vu.
const NO_CC: u8 = 0xFF;

/// Vidéo par défaut de chaque programme de `structure` : sa 1re vidéo analysée et indexée
/// (`slot` non nul) dans l'ordre de la PMT.
fn reference_videos(structure: &TsStructure, slot: &[u16]) -> Vec<(u16, Option<u16>)> {
    structure
        .programs
        .iter()
        .map(|prog| {
            let video = prog
                .streams
                .iter()
                .find(|e| e.analysed && slot[usize::from(e.pid)] != 0)
                .map(|e| e.pid);
            (prog.number, video)
        })
        .collect()
}

impl<'o> Indexer<'o> {
    fn new(out: &'o TsIndex, syntax: SyntaxLevel, disc: &Arc<Discontinuities>) -> Self {
        // Une 2e passe sur le même index garde la liste de la 1re (la même en production).
        let _ = out.disc.set(Arc::clone(disc));
        Indexer {
            out,
            structure: StructureBuilder::new(out.format()),
            generation: 0,
            slot: vec![0; PID_COUNT],
            tracks: Vec::new(),
            pcr_slot: vec![false; PID_COUNT],
            pcr: BTreeMap::new(),
            epochs: Epochs::default(),
            clock: ArrivalClock::new(),
            units: Units::new(),
            syntax,
            serials: Vec::new(),
            frame_steps: Vec::new(),
            lost_added: Vec::new(),
            before_pmt: BeforePmt::new(),
            start_clock: StartClock::default(),
            syntax_msgs: Vec::new(),
            rows: Vec::new(),
            losses: LossTracker::new(),
            last_cc: vec![NO_CC; PID_COUNT],
            disc: disc.cursor(),
            declared: 0,
            declared_lost: 0,
            pid_declared: vec![0; PID_COUNT],
            soft: Arc::from([]),
            soft_next: 0,
            soft_reached: 0,
            pid_soft: Vec::new(),
        }
    }

    /// Limites reconstituées (voir `IndexOptions::soft_boundaries`).
    fn with_soft_boundaries(mut self, soft: &Arc<[u64]>) -> Self {
        if !soft.is_empty() {
            self.soft = Arc::clone(soft);
            self.pid_soft = vec![0; PID_COUNT];
        }
        self
    }

    /// Limites reconstituées atteintes par le paquet d'offset `offset` (chaque piste marquera
    /// son prochain RAP daté), puis `true` si aucun paquet de `pid` à charge utile n'a été lu
    /// depuis la dernière. Seul un tel paquet (`payload`) consomme la marque : le compteur n'est
    /// pas contrôlé sur les autres.
    fn soft_first(
        &mut self,
        offset: u64,
        pid: u16,
        payload: bool,
        sink: &mut dyn MessageSink,
    ) -> bool {
        if self.pid_soft.is_empty() {
            return false;
        }
        while self.soft_next < self.soft.len() && self.soft[self.soft_next] <= offset {
            self.soft_next += 1;
            self.soft_reached = self.soft_reached.wrapping_add(1);
            for track in self.tracks.iter_mut().flatten() {
                track.gate.soft_boundary(offset);
                track.pass(Item::Soft(offset), sink);
            }
        }
        let seen = &mut self.pid_soft[usize::from(pid)];
        let first = *seen != self.soft_reached;
        if payload {
            *seen = self.soft_reached;
        }
        first
    }

    /// Discontinuité déclarée atteinte par le paquet d'offset `offset` (voir le module
    /// `epochs`) : chaque programme ouvre une époque à cet offset ; chaque vidéo ouvrira un
    /// segment de PTS à son prochain RAP commencé à partir de ce paquet, sans
    /// `ts-pts-discontinuity` ; le déroulement des PCR repart, la paire de PCR des unités aussi,
    /// et l'horloge prendra le PCR suivant de chaque PID comme une discontinuité ; l'historique
    /// des compteurs de continuité est oublié (`pid_declared` : un PID pas encore revu depuis la
    /// déclaration n'a plus de dernier compteur). Coût indépendant du nombre de PID vus, hors
    /// pistes et PID de PCR.
    fn declare(&mut self, offset: u64, packet: u64, sink: &mut dyn MessageSink) {
        self.declared = self.declared.wrapping_add(1);
        self.losses.restart();
        let lost = self.disc.lost();
        if lost {
            self.declared_lost = self.declared;
            self.losses
                .note(None, packet.saturating_sub(1), packet, offset);
        }
        for t in self.pcr.values_mut() {
            t.unwrap = TsUnwrapper::new(33);
            t.declared = true;
            for &prog in &t.programs {
                self.epochs.declare(prog, offset);
            }
        }
        for track in self.tracks.iter_mut().flatten() {
            track.gate.clock_break(offset, lost);
            if lost {
                track.gate.stream_loss(offset, packet);
            }
            track.pass(Item::Declared(offset, lost), sink);
        }
        for pid in self.start_clock.junction() {
            self.pmt_dated(pid, false);
        }
        self.units.declare();
        self.clock.declare(offset);
    }

    /// La PMT qui a déclaré la vidéo `pid` est arrivée tôt (`near`), ou rien ne le dit.
    fn pmt_dated(&mut self, pid: u16, near: bool) {
        let slot = usize::from(self.slot[usize::from(pid)]);
        let track = slot.checked_sub(1).and_then(|i| self.tracks.get_mut(i));
        let Some(track) = track.and_then(Option::as_mut) else {
            return;
        };
        track.gate.pmt_dated(near);
        // Une perte d'avant cette PMT : ce n'est pas un bord normal.
        let damaged = self.losses.damaged_from();
        if near && damaged.is_none_or(|d| d >= track.pmt_packet) {
            let mut sh = self.out.write();
            if let Some(v) = sh.videos.iter_mut().find(|v| v.pid == pid) {
                v.begun_before_pmt = false;
            }
        }
    }

    /// Créneau d'une suite `BadSync` lue (voir `BadSyncRun`) : lu comme un paquet si son
    /// en-tête est cohérent, c'est-à-dire PID déjà vu et compteur de continuité qui continue la
    /// chaîne du dernier paquet accepté de ce PID (le suivant, ou le même sans charge utile) ;
    /// sinon sauté.
    fn held_slot(&mut self, slot: &HeldSlot, sink: &mut dyn MessageSink) -> Result<(), StoreError> {
        let Some(p) = slot.packet() else {
            self.losses.unreadable(slot.index);
            return Ok(());
        };
        let h = &p.packet.header;
        let pid = usize::from(h.pid);
        // PID pas encore revu depuis une discontinuité déclarée : pas de dernier compteur.
        let last = Some(self.last_cc[pid])
            .filter(|&c| c != NO_CC && self.pid_declared[pid] == self.declared);
        if !continues(last, *h) {
            self.losses.unreadable(slot.index);
            return Ok(());
        }
        self.packet(&p, sink)
    }

    /// Envoie les lignes `param_sets` prêtes (avant tout lot d'images).
    fn send_rows(&mut self) -> Result<(), StoreError> {
        if self.rows.is_empty() {
            return Ok(());
        }
        self.out
            .store
            .put_param_sets(std::mem::take(&mut self.rows))
    }

    /// Verse les messages de syntaxe prêts dans le puits de l'analyse `Syntax`.
    fn flush_syntax(&mut self, sink: &mut dyn IndexSink) {
        for m in self.syntax_msgs.drain(..) {
            sink.push_syntax(m);
        }
    }

    /// Lots d'unités prêts pleins : envoyés tout de suite (hors de tout verrou), avec les
    /// segments de leurs pistes. Pic côté producteur : jusqu'à un lot plein par programme
    /// réunis avant l'envoi, il croît donc avec le nombre de programmes.
    fn drain_units(&mut self) -> Result<(), StoreError> {
        let (mut rows, mut segs) = (Vec::new(), Vec::new());
        for (r, s) in self.units.take_full(&self.epochs) {
            rows.extend(r);
            segs.extend(s);
        }
        // Événements relevés joints au même envoi (un lot plein d'événements suffit à le
        // déclencher).
        let events = self.units.take_events();
        if rows.is_empty() && segs.is_empty() && events.is_empty() {
            return Ok(());
        }
        self.out
            .store
            .put_units_with_events(rows, segs, Vec::new(), events)
    }

    /// Envoie unités, segments de piste, horizons et événements relevés de tous les programmes ;
    /// `finished` : l'indexation est allée au bout (tout est publié).
    fn publish_units(&mut self, finished: bool, position: u64) -> Result<(), StoreError> {
        if self.units.dirty() {
            self.drain_units()?;
        }
        // Tous les programmes dans un même envoi : lots pleins (MAX_BATCH_ROWS), pas un reste
        // par programme ; segments et horizons sur le dernier lot, publiés une fois toutes ces
        // unités validées.
        let (mut rows, mut track_segs, mut horizons) = (Vec::new(), Vec::new(), Vec::new());
        for program in self.units.programs() {
            let (r, s, h) = self
                .units
                .publish(program, finished, position, &self.epochs);
            rows.extend(r);
            track_segs.extend(s);
            horizons.extend(h);
        }
        // Événements relevés depuis l'envoi précédent : joints au même envoi (aucun petit lot
        // de plus par publication).
        let events = self.units.take_events();
        if !rows.is_empty() || !track_segs.is_empty() || !horizons.is_empty() || !events.is_empty()
        {
            self.out
                .store
                .put_units_with_events(rows, track_segs, horizons, events)?;
        }
        Ok(())
    }

    /// Piste mise à jour (unité d'une piste de données décidée) : en mémoire, puis en base.
    fn update_track(&self, row: TrackRow) -> Result<(), StoreError> {
        {
            let mut sh = self.out.write();
            if let Some(r) = sh.tracks.iter_mut().find(|r| r.pid == row.pid) {
                *r = row.clone();
            }
        }
        self.out.store.put_tracks(vec![row])
    }

    fn store(&self) -> &Store {
        &self.out.store
    }

    fn packet(
        &mut self,
        p: &ScannedPacket<'_>,
        sink: &mut dyn MessageSink,
    ) -> Result<(), StoreError> {
        if self.disc.hit(p.offset) {
            self.declare(p.offset, p.index, sink);
        }
        let h = p.packet.header;
        if self.soft_first(p.offset, h.pid, h.afc & 1 != 0, sink) {
            // 1er paquet du PID après une limite reconstituée : son trou de compteur est marqué.
            let mut soft = SoftSink {
                inner: sink,
                pid: p.packet.header.pid,
            };
            return self.declared_packet(p, &mut soft);
        }
        self.declared_packet(p, sink)
    }

    /// Paquet lu, avec `discontinuity_indicator` si c'est le 1er de son PID après une
    /// discontinuité déclarée.
    fn declared_packet(
        &mut self,
        p: &ScannedPacket<'_>,
        sink: &mut dyn MessageSink,
    ) -> Result<(), StoreError> {
        let pid = p.packet.header.pid;
        let seen = &mut self.pid_declared[usize::from(pid)];
        if *seen != self.declared {
            // 1er paquet du PID après une jonction déclarée : assembleurs de PES repartis à neuf,
            // paquet lu avec `discontinuity_indicator`.
            let lost = *seen < self.declared_lost;
            *seen = self.declared;
            self.junction(p, lost, sink);
            let mut packet = p.packet;
            packet
                .adaptation
                .get_or_insert(AdaptationField {
                    discontinuity: false,
                    random_access: false,
                    pcr: None,
                })
                .discontinuity = true;
            let marked = ScannedPacket {
                offset: p.offset,
                index: p.index,
                packet,
            };
            return self.read_packet(&marked, sink);
        }
        self.read_packet(p, sink)
    }

    /// Jonction déclarée devant `p`, 1er paquet de son PID qui la suit (`lost` : un segment a été
    /// perdu depuis le dernier paquet du PID) : les assembleurs de PES du PID la franchissent.
    fn junction(&mut self, p: &ScannedPacket<'_>, lost: bool, sink: &mut dyn MessageSink) {
        let pid = p.packet.header.pid;
        let slot = usize::from(self.slot[usize::from(pid)]);
        if let Some(track) = slot
            .checked_sub(1)
            .and_then(|i| self.tracks.get_mut(i))
            .and_then(Option::as_mut)
        {
            track.asm.junction(p, lost, sink);
        }
        if let Some((i, _)) = self.units.track_of(pid) {
            self.units.junction(i, p, lost, sink);
        }
    }

    fn read_packet(
        &mut self,
        p: &ScannedPacket<'_>,
        sink: &mut dyn MessageSink,
    ) -> Result<(), StoreError> {
        let last_cc = std::mem::replace(
            &mut self.last_cc[usize::from(p.packet.header.pid)],
            p.packet.header.cc,
        );
        if self.before_pmt.counting && self.slot[usize::from(p.packet.header.pid)] == 0 {
            self.before_pmt.see(p, last_cc);
        }
        self.losses.see(p);
        self.structure.push(p, sink);
        if self.structure.generation() != self.generation {
            self.generation = self.structure.generation();
            self.follow_structure((p.offset, p.index), sink)?;
            self.before_pmt.follow(&self.structure);
        }
        for (pid, near) in self.start_clock.see(p, self.before_pmt.counting) {
            self.pmt_dated(pid, near);
        }
        let pid = usize::from(p.packet.header.pid);
        if let Some(af) = p.packet.adaptation
            && af.discontinuity
            && af.pcr.is_none()
            && self.pcr_slot.get(pid) == Some(&true)
            && let Some(t) = self.pcr.get_mut(&p.packet.header.pid)
        {
            t.announced = true;
        }
        if self.pcr_slot.get(pid) == Some(&true)
            && let Some(pcr) = p.packet.adaptation.and_then(|a| a.pcr.map(|v| (v, a)))
            && let Some(t) = self.pcr.get_mut(&p.packet.header.pid)
        {
            let (v, af) = pcr;
            // 1er PCR après une discontinuité déclarée : il amorce la base qu'elle a ouverte
            // (une rupture, une époque, un segment), même avec `discontinuity_indicator`.
            let declared = std::mem::take(&mut t.declared);
            let announced = std::mem::take(&mut t.announced);
            if af.discontinuity && !declared {
                // Nouvelle base de temps : le déroulement repart, le prochain RAP des vidéos
                // du programme ouvre un segment de PTS.
                t.unwrap = TsUnwrapper::new(33);
                for &vp in &t.videos {
                    let slot = usize::from(self.slot[usize::from(vp)]);
                    if let Some(track) = slot
                        .checked_sub(1)
                        .and_then(|i| self.tracks.get_mut(i))
                        .and_then(Option::as_mut)
                    {
                        track.gate.clock_break(p.offset, false);
                        track.pass(Item::Discontinuity(p.offset), sink);
                    }
                }
            }
            let base = t.unwrap.unwrap(v.base);
            let ticks = base.saturating_mul(300) + i64::from(v.ext);
            self.units
                .see_pcr(p.packet.header.pid, p.offset, ticks, af.discontinuity);
            for &prog in &t.programs {
                self.epochs.see_pcr(prog, p.offset, ticks, af.discontinuity);
            }
            self.clock
                .see(p.packet.header.pid, p.offset, v, af.discontinuity);
            t.buf.push(PcrRow {
                pid: p.packet.header.pid,
                packet_index: p.index,
                offset: p.offset,
                pcr: ticks,
                discontinuity: af.discontinuity || declared || announced,
            });
            // Tampon borné quelle que soit la période de publication.
            if t.buf.len() >= MAX_PCR_PENDING {
                let rows = std::mem::take(&mut t.buf);
                self.out.store.put_pcrs(rows)?;
            }
        }
        let slot = usize::from(self.slot.get(pid).copied().unwrap_or(0));
        if let Some(i) = slot.checked_sub(1) {
            let (msgs, rows) = (&mut self.syntax_msgs, &mut self.rows);
            let forced = self
                .tracks
                .get_mut(i)
                .and_then(Option::as_mut)
                .and_then(|t| {
                    t.gate.damaged_from = self.losses.damaged_from();
                    t.push(p, sink);
                    t.take_syntax(msgs, rows);
                    t.builder.forced(sink)
                });
            self.send_rows()?;
            if let Some(b) = forced {
                self.apply(vec![(i, b)])?;
            }
        }
        if let Some((i, _)) = self.units.track_of(p.packet.header.pid) {
            if let Some(row) = self.units.push(i, p, &self.epochs, sink) {
                self.update_track(row)?;
            }
            if self.units.dirty() {
                self.drain_units()?;
            }
        }
        Ok(())
    }

    /// Suit une nouvelle structure : PID vidéo retirés figés (fin de flux), nouveaux PID indexés,
    /// PID de PCR mis à jour. Les messages sont émis hors du verrou. `at` : offset et numéro du paquet lu.
    fn follow_structure(
        &mut self,
        at: (u64, u64),
        sink: &mut dyn MessageSink,
    ) -> Result<(), StoreError> {
        let offset = at.0;
        let structure = self.structure.structure();
        let mut wanted: Vec<(u16, Codec)> = Vec::new();
        for st in structure.programs.iter().flat_map(|p| &p.streams) {
            if let (true, StreamKind::Video(Some(codec))) = (st.analysed, st.kind)
                && wanted.iter().all(|w| w.0 != st.pid)
            {
                wanted.push((st.pid, codec));
            }
        }
        let video_pids: Vec<u16> = wanted.iter().map(|w| w.0).collect();
        self.freeze_removed(&wanted, sink)?;
        let mut resumed = Vec::new();
        let references;
        {
            let mut sh = self.out.write();
            for (pid, codec) in wanted {
                let p = usize::from(pid);
                if self.slot[p] != 0 {
                    continue;
                }
                match sh.videos.iter().position(|v| v.pid == pid) {
                    // PID revenu : son index (figé) reprend, en ajout, dans un nouveau segment de
                    // PTS (`ts-pts-discontinuity`, sauf à une discontinuité déclarée).
                    Some(i) if sh.videos[i].codec == codec && self.tracks[i].is_none() => {
                        let v = &sh.videos[i];
                        let base = v.published();
                        let mut t = Track::new(pid, codec, base, v.last_pts(), self.syntax);
                        t.builder.events.set_serial_base(self.serials[i]);
                        t.gate = Gate::new(self.lost_added[i]);
                        let seg = v.segments.last().map_or(0, |s| s.seg + 1);
                        t.builder.resume(seg, self.frame_steps[i]);
                        // PID pas revu depuis une discontinuité déclarée : son retour y est
                        // annoncé, ce n'est pas un défaut (SEG.DISC.01).
                        if self.pid_declared[p] == self.declared {
                            resumed.push((pid, base));
                        }
                        self.tracks[i] = Some(t);
                        self.slot[p] = u16::try_from(i + 1).unwrap_or(0);
                    }
                    // Même PID, autre codec : non indexé (un PID n'a qu'un index).
                    Some(_) => {}
                    None => {
                        let why = self.before_pmt.declare(&structure, pid);
                        let begun = why.0 == LostWhy::BeforePmt;
                        sh.videos.push(VideoIndex::new(pid, codec, begun));
                        let mut t = Track::new(pid, codec, 0, None, self.syntax);
                        let why = (why, self.declared);
                        self.start_clock.head(&mut t, why, &structure, at);
                        self.tracks.push(Some(t));
                        self.serials.push(0);
                        self.frame_steps.push(None);
                        self.lost_added.push(0);
                        self.slot[p] = u16::try_from(self.tracks.len()).unwrap_or(0);
                    }
                }
            }
            self.pcr_slot.fill(false);
            for t in self.pcr.values_mut() {
                t.videos.clear();
                t.programs.clear();
            }
            for prog in &structure.programs {
                let Some(pcr) = prog.pcr_pid else {
                    continue;
                };
                if let Some(f) = self.pcr_slot.get_mut(usize::from(pcr)) {
                    *f = true;
                }
                let t = self.pcr.entry(pcr).or_insert_with(|| PcrTrack {
                    unwrap: TsUnwrapper::new(33),
                    buf: Vec::new(),
                    videos: Vec::new(),
                    programs: Vec::new(),
                    declared: false,
                    announced: false,
                });
                t.programs.push(prog.number);
                t.videos
                    .extend(prog.streams.iter().filter(|e| e.analysed).map(|e| e.pid));
            }
            // Vidéo par défaut de chaque programme, publiée sous le **même** verrou que la
            // structure : un lecteur ne voit jamais une PMT dont la vidéo n'est pas encore
            // référencée (C11).
            references = reference_videos(&structure, &self.slot);
            sh.references = references
                .iter()
                .filter_map(|&(p, v)| Some((p, v?)))
                .collect();
            follow_pcr_pids(&mut sh.pcr_pids, &structure, offset);
            sh.declarations.follow(&structure, offset);
            sh.descriptors.follow(&structure, offset, |s| s.video);
            sh.timing_descriptors
                .follow(&structure, offset, |s| s.timing);
            sh.structure = structure.clone();
            sh.generations.structure += 1;
        }
        self.before_pmt.report(offset, sink);
        for (pid, base) in resumed {
            let back = Message::new(
                &PTS_DISCONTINUITY,
                Severity::Warning,
                Family::Video,
                SUB_FAMILY,
            );
            sink.push(back.param("pid", Param::Pid(pid)).pid(pid).frame(base));
        }
        self.follow_tracks(&structure, &video_pids, sink)
    }

    /// Fige les pistes vidéo absentes de `wanted` (fin de flux) : tout est publié, jeux de
    /// paramètres d'abord ; leur numérotation des jeux est gardée pour un retour du PID.
    fn freeze_removed(
        &mut self,
        wanted: &[(u16, Codec)],
        sink: &mut dyn MessageSink,
    ) -> Result<(), StoreError> {
        let mut frozen = Vec::new();
        for i in 0..self.tracks.len() {
            let keep = self.tracks[i]
                .as_ref()
                .is_none_or(|t| wanted.contains(&(t.pid, t.codec)));
            if keep {
                continue;
            }
            if let Some(mut t) = self.tracks[i].take() {
                self.slot[usize::from(t.pid)] = 0;
                t.finish(sink);
                t.take_syntax(&mut self.syntax_msgs, &mut self.rows);
                self.serials[i] = t.builder.events.next_serial();
                self.frame_steps[i] = t.builder.known();
                self.lost_added[i] = t.gate.added();
                if let Some(b) = t.builder.publish(true) {
                    frozen.push((i, b));
                }
            }
        }
        self.send_rows()?;
        self.apply(frozen)
    }

    /// Pistes de la nouvelle structure (hors du verrou : la fin d'une piste retirée émet des
    /// messages).
    fn follow_tracks(
        &mut self,
        structure: &TsStructure,
        video_pids: &[u16],
        sink: &mut dyn MessageSink,
    ) -> Result<(), StoreError> {
        let new_rows = self.units.follow(
            structure,
            &|pid| video_pids.contains(&pid),
            &self.epochs,
            sink,
        );
        if !new_rows.is_empty() {
            let mut sh = self.out.write();
            for r in &new_rows {
                let at = sh.tracks.partition_point(|t| t.pid < r.pid);
                sh.tracks.insert(at, r.clone());
            }
        }
        if !new_rows.is_empty() {
            self.out.store.put_tracks(new_rows)?;
        }
        Ok(())
    }

    /// Publie des lots : d'abord en mémoire, sous le verrou d'écriture (table compacte, traîne,
    /// segments), puis envoi du détail à l'écrivain hors du verrou (C14).
    fn apply(&self, batches: Vec<(usize, Batch)>) -> Result<(), StoreError> {
        if batches.is_empty() {
            return Ok(());
        }
        let outgoing = self.publish_in_memory(batches, |_| {})?;
        self.send(outgoing)
    }

    /// Partie « mémoire » de la publication ; `also` est appliqué sous le même verrou.
    fn publish_in_memory(
        &self,
        batches: Vec<(usize, Batch)>,
        also: impl FnOnce(&mut Shared),
    ) -> Result<Vec<Outgoing>, StoreError> {
        let store = self.store();
        let pids: Vec<Option<u16>> = {
            let sh = self.out.read();
            batches
                .iter()
                .map(|(i, _)| sh.videos.get(*i).map(|v| v.pid))
                .collect()
        };
        // Validations lues avant le verrou d'écriture (le magasin a son propre verrou, jamais
        // tenu pendant une écriture en base).
        let committed: Vec<(usize, u32, Vec<u8>, Batch)> = batches
            .into_iter()
            .zip(pids)
            .filter_map(|((i, b), pid)| {
                let rows = b.rows();
                Some((i, store.committed_frames(u32::from(pid?)), rows, b))
            })
            .collect();
        let mut outgoing = Vec::with_capacity(committed.len());
        let mut sh = self.out.write();
        for (i, done, rows, b) in committed {
            let Some(v) = sh.videos.get_mut(i) else {
                continue;
            };
            let first = v.published();
            v.frames.push(&b.entries(first), &b.by_pres, &rows, done)?;
            v.es_bytes += b.records.iter().map(|r| u64::from(r.size)).sum::<u64>();
            let lost = b.records.iter().filter(|r| r.integrity().is_start_lost());
            v.start_lost += u32::try_from(lost.count()).unwrap_or(u32::MAX);
            // PID revenu : sa première access unit peut être écartée sans position connue ; elle suit
            // tout ce qui est publié.
            let ends = v.segments.last().map(|s| s.last_offset);
            let known = v.skipped.last().copied().max(ends).unwrap_or(0);
            v.extend_segments(&b.segments);
            let room = MAX_SKIPPED - v.skipped.len();
            let skipped = b.skipped.iter().take(room);
            v.skipped.extend(skipped.map(|&s| s.max(known)));
            outgoing.push((v.pid, first, rows));
            sh.generations.frames += 1;
        }
        also(&mut sh);
        drop(sh);
        // Après le verrou de l'index : une attente réveillée relit l'index sans s'y bloquer.
        self.out.changed.notify();
        Ok(outgoing)
    }

    /// Envoie le détail publié à l'écrivain (peut attendre la file : jamais sous le verrou).
    fn send(&self, outgoing: Vec<Outgoing>) -> Result<(), StoreError> {
        for (pid, first, rows) in outgoing {
            self.store()
                .put_frames(u32::from(pid), first, RECORD_BYTES, rows)?;
        }
        Ok(())
    }

    /// Publie le préfixe stable (ou tout, `all`) et l'avancement ; `complete` n'est jamais
    /// publié ici (voir [`Indexer::complete`]).
    fn publish(&mut self, all: bool, done: u64) -> Result<(), StoreError> {
        self.send_rows()?;
        let batches: Vec<(usize, Batch)> = self
            .tracks
            .iter_mut()
            .enumerate()
            .filter_map(|(i, t)| Some((i, t.as_mut()?.builder.publish(all)?)))
            .collect();
        // Traîne validée depuis la dernière publication : libérée même sans nouveau lot.
        let committed: Vec<(u16, u32)> = self
            .out
            .read()
            .videos
            .iter()
            .map(|v| (v.pid, self.store().committed_frames(u32::from(v.pid))))
            .collect();
        let epochs = self.epochs.take_delta();
        let mut losses = self.losses.take();
        let rate = self.clock.median_rate_bps();
        let outgoing = self.publish_in_memory(batches, |sh| {
            release(sh, &committed);
            sh.progress.bytes_done = done;
            sh.epochs.apply(epochs);
            sh.losses.append(&mut losses);
            sh.ts_rate_bps = rate;
        })?;
        self.send(outgoing)?;
        for t in self.pcr.values_mut() {
            if !t.buf.is_empty() {
                self.out.store.put_pcrs(std::mem::take(&mut t.buf))?;
            }
        }
        self.publish_units(all, done)
    }

    /// Fin d'une indexation allée au bout : tout est validé en base (messages compris, C9),
    /// la traîne libérée, puis `complete` publié (faux si le contrôle de fin `checked` a échoué).
    fn complete(
        &self,
        sink: &mut dyn IndexSink,
        checked: bool,
        end: u64,
    ) -> Result<(), StoreError> {
        sink.flush()?;
        let status = if checked {
            RunStatus::Complete
        } else {
            RunStatus::Failed
        };
        sink.end_syntax(status, end)?;
        self.store().flush()?;
        // Journal tronqué par l'écrivain, sans attendre (WORK.MAX.01).
        self.store().index_done()?;
        let committed: Vec<(u16, u32)> = self
            .out
            .read()
            .videos
            .iter()
            .map(|v| (v.pid, self.store().committed_frames(u32::from(v.pid))))
            .collect();
        let mut sh = self.out.write();
        release(&mut sh, &committed);
        sh.progress.complete = checked;
        Ok(())
    }

    fn finish(&mut self, sink: &mut dyn MessageSink) {
        for t in self.tracks.iter_mut().flatten() {
            t.gate.damaged_from = self.losses.damaged_from();
            t.finish(sink);
            t.take_syntax(&mut self.syntax_msgs, &mut self.rows);
        }
        self.units.finish(&self.epochs, sink);
    }
}

/// Libère la traîne validée de chaque vidéo (`(PID, committed_frames)`).
fn release(sh: &mut Shared, committed: &[(u16, u32)]) {
    for v in &mut sh.videos {
        if let Some(&(_, n)) = committed.iter().find(|(pid, _)| *pid == v.pid) {
            v.frames.release_committed(n);
        }
    }
}

/// Puits de l'indexeur : messages, et validation de ceux déjà poussés avant la fin (C9).
pub(crate) trait IndexSink: MessageSink {
    /// Envoie et fait valider les messages en attente.
    ///
    /// # Errors
    /// Celles de la base (`Discarded`, `WriterStopped`, `WriterFailed`).
    fn flush(&mut self) -> Result<(), StoreError>;

    /// Message de syntaxe vidéo : dans l'analyse `Syntax` s'il y en a une (F8), sinon avec les
    /// autres.
    fn push_syntax(&mut self, m: Message) {
        self.push(m);
    }

    /// Avancement de l'analyse `Syntax` (sans effet sans elle).
    fn syntax_progress(&mut self, _done: u64) {}

    /// Fin de l'analyse `Syntax` : `Complete` (messages validés, avancement `end`) ou passe
    /// interrompue (sans effet sans elle, ou si une autre l'a remplacée).
    ///
    /// # Errors
    /// Celles de la base, pour `Complete` seulement.
    fn end_syntax(&mut self, _status: RunStatus, _end: u64) -> Result<(), StoreError> {
        Ok(())
    }

    /// Erreur à rendre avant toute lecture (analyse `Syntax` refusée au lancement).
    fn take_failure(&mut self) -> Option<StoreError> {
        None
    }
}

impl IndexSink for StoreSink {
    fn flush(&mut self) -> Result<(), StoreError> {
        StoreSink::flush(self)
    }
}

/// Puits sans validation (tests, `index`) : `flush` ne fait rien.
struct Plain<'a>(&'a mut dyn MessageSink);

impl MessageSink for Plain<'_> {
    fn push(&mut self, m: Message) {
        self.0.push(m);
    }
}

impl IndexSink for Plain<'_> {
    fn flush(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

/// Puits possédé par le fil d'indexation.
pub(crate) enum OwnedSink {
    Plain(Box<dyn MessageSink>),
    Store(StoreSink),
    /// Messages de l'indexation dans l'analyse 0, ceux de la syntaxe vidéo dans l'analyse
    /// `Syntax` ouverte au lancement (F8 : un contrôle à la demande la remplace).
    WithSyntax {
        main: StoreSink,
        syntax: StoreSink,
        run: RunReporter,
    },
    /// Analyse `Syntax` refusée par la base au lancement : l'indexation échoue d'emblée sur
    /// cette erreur (`IndexSink::take_failure`).
    Refused(Option<StoreError>),
}

impl OwnedSink {
    /// Puits de la base `store` : en niveau `Full`, une analyse `Syntax` est ouverte ici (sur
    /// `bytes_total` octets).
    ///
    /// # Errors
    /// Celle de `Store::begin_run` : pas de repli sur l'analyse 0 (F8 : un contrôle ultérieur
    /// doublerait les messages) ; l'indexation doit échouer sur elle ([`OwnedSink::Refused`]).
    pub(crate) fn for_store(
        store: &Arc<Store>,
        syntax: SyntaxLevel,
        bytes_total: u64,
    ) -> Result<Self, StoreError> {
        let main = store.message_sink();
        if syntax == SyntaxLevel::IndexOnly {
            return Ok(OwnedSink::Store(main));
        }
        let run = store.begin_run(ma_store::RunKind::Syntax, String::new(), bytes_total)?;
        Ok(OwnedSink::WithSyntax {
            main,
            syntax: store.message_sink_in(run),
            run: RunReporter::new(Arc::clone(store), ma_store::RunKind::Syntax, run),
        })
    }
}

impl MessageSink for OwnedSink {
    fn push(&mut self, m: Message) {
        match self {
            OwnedSink::Plain(s) => s.push(m),
            OwnedSink::Store(s) | OwnedSink::WithSyntax { main: s, .. } => s.push(m),
            OwnedSink::Refused(_) => {}
        }
    }
}

impl IndexSink for OwnedSink {
    fn flush(&mut self) -> Result<(), StoreError> {
        match self {
            OwnedSink::Plain(_) | OwnedSink::Refused(_) => Ok(()),
            OwnedSink::Store(s) => s.flush(),
            OwnedSink::WithSyntax { main, syntax, .. } => {
                main.flush()?;
                syntax.flush()
            }
        }
    }

    fn push_syntax(&mut self, m: Message) {
        match self {
            OwnedSink::WithSyntax { syntax, .. } => syntax.push(m),
            _ => self.push(m),
        }
    }

    fn take_failure(&mut self) -> Option<StoreError> {
        match self {
            OwnedSink::Refused(e) => e.take(),
            _ => None,
        }
    }

    fn syntax_progress(&mut self, done: u64) {
        if let OwnedSink::WithSyntax { run, .. } = self {
            // Erreur de la base : rendue par l'envoi suivant de l'indexation.
            let _ = run.progress(done);
        }
    }

    fn end_syntax(&mut self, status: RunStatus, end: u64) -> Result<(), StoreError> {
        let OwnedSink::WithSyntax { syntax, run, .. } = self else {
            return Ok(());
        };
        if status == RunStatus::Complete {
            syntax.flush()?;
            run.complete(end)
        } else {
            run.abort(status);
            Ok(())
        }
    }
}

/// Source vue par l'indexeur : une lecture courte avant la taille d'ouverture est une
/// troncature. Les octets lus avant sont rendus (le scanner les traite, puis s'arrête) et
/// l'erreur est retenue, avec l'offset de la lecture en échec : celle de la source à la
/// relecture, sinon `Truncated`.
///
/// Lecture qui atteint un segment en échec d'une ressource segmentée (le contrat de [`ReadAt`]
/// fait échouer toute la lecture) : ses octets sains, jusqu'au début de ce segment
/// ([`ReadAt::failure_start`]), sont relus et rendus avant que l'erreur soit retenue ; sans quoi
/// la fin du segment sain précédent serait perdue de l'index sans être marquée.
pub(crate) struct Guarded<'s> {
    inner: &'s dyn ReadAt,
    failure: Mutex<Option<(u64, IoError)>>,
    /// Offset de la dernière lecture rendue en erreur (`u64::MAX` : aucune).
    failed_at: AtomicU64,
}

impl<'s> Guarded<'s> {
    pub(crate) fn new(inner: &'s dyn ReadAt) -> Self {
        Guarded {
            inner,
            failure: Mutex::new(None),
            failed_at: AtomicU64::new(u64::MAX),
        }
    }

    fn fail(&self, at: u64, e: IoError) {
        let mut f = self.failure.lock().unwrap_or_else(PoisonError::into_inner);
        f.get_or_insert((at, e));
    }

    /// Erreur retenue et l'offset de la lecture en échec.
    pub(crate) fn take_failure(&self) -> Option<(u64, IoError)> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Une erreur est retenue : les données rendues s'arrêtent avant elle.
    pub(crate) fn failed(&self) -> bool {
        let f = self.failure.lock().unwrap_or_else(PoisonError::into_inner);
        f.is_some()
    }

    /// Offset de la dernière lecture rendue en erreur.
    pub(crate) fn take_failed_at(&self) -> Option<u64> {
        Some(self.failed_at.swap(u64::MAX, Ordering::Relaxed)).filter(|&a| a != u64::MAX)
    }

    /// Après une lecture en échec qui commençait à `at` (erreur `e`) : octet où reprendre, si
    /// la source le permet (segment perdu d'une ressource segmentée, `Source::resume_after`, qui
    /// y déclare une discontinuité) ; toujours au-delà de `at`.
    pub(crate) fn resume(&self, at: u64, e: &IoError) -> Option<u64> {
        if !matches!(e, IoError::Net { .. } | IoError::Truncated { .. }) {
            return None;
        }
        self.inner
            .resume_point(at)
            .filter(|&r| r > at && r <= self.len())
    }
}

impl ReadAt for Guarded<'_> {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let avail = self.len().saturating_sub(offset);
        let mut want = usize::try_from(avail).map_or(buf.len(), |a| a.min(buf.len()));
        let mut done = 0;
        // Segment en échec atteint par la lecture : (son début, l'erreur), retenue une fois ses
        // octets sains relus.
        let mut deferred = None;
        while done < want {
            let at = offset + done as u64;
            match self.inner.read_at(at, &mut buf[done..want]) {
                Ok(0) => {
                    self.fail(
                        at,
                        IoError::Truncated {
                            expected_len: self.len(),
                            actual_len: at,
                        },
                    );
                    break;
                }
                Ok(n) => done += n,
                Err(e) => {
                    let end = offset + want as u64;
                    if deferred.is_none()
                        && let Some(s) = self.inner.failure_start(at).filter(|&s| s > at && s < end)
                    {
                        want = usize::try_from(s - offset).unwrap_or(want);
                        deferred = Some((s, e));
                        continue;
                    }
                    if done == 0 && deferred.is_none() {
                        self.failed_at.store(at, Ordering::Relaxed);
                        return Err(e);
                    }
                    self.fail(at, e);
                    break;
                }
            }
        }
        if let Some((s, e)) = deferred
            && done == want
        {
            self.fail(s, e);
        }
        Ok(done)
    }
}

/// Indexe `src` à partir de `start` (octet 0x47 du 1er paquet) dans `out`, en un seul passage.
///
/// Toutes les `publish_every`, le préfixe stable est publié (en mémoire, puis envoyé à la base
/// de `out`) ; `cancel` et la suppression de la base sont consultés à chaque bloc de
/// `chunk_size` octets. En fin de fichier, tout est publié, validé en base (`Store::flush`), et
/// `progress().complete` devient vrai. Les messages vont dans `sink` (en production,
/// [`crate::TsFile`] passe le puits de la base, vidé et validé avant `complete`).
///
/// # Errors
/// `Cancelled` si `cancel` passe à vrai, `Io` si la source échoue ou est tronquée (une lecture
/// courte avant sa taille d'ouverture), `Store` si la base refuse une écriture (supprimée,
/// écrivain arrêté). Sur `Cancelled` et `Io`, le préfixe stable déjà vu est publié (au mieux) et
/// reste valable ; sur `Io`, il est aussi validé en base au retour. Sur `Store`, l'indexation
/// s'arrête net, sans autre publication : reste ce qui était publié en mémoire avant l'erreur
/// (le lot dont l'envoi a échoué compris), lisible tant que la base existe (après `discard`, le
/// détail déjà validé ne l'est plus). Si le contrôle de fin échoue (`Io(Modified)`), c'est lui
/// qui est rendu, même si la base échoue ensuite.
pub fn index(
    src: &dyn ReadAt,
    start: u64,
    out: &TsIndex,
    opts: &IndexOptions,
    sink: &mut dyn MessageSink,
    cancel: &AtomicBool,
) -> Result<(), IndexError> {
    index_then(
        src,
        start,
        out,
        opts,
        &mut Plain(sink),
        cancel,
        Box::new(|| Ok(())),
        &mut [],
    )
}

/// [`index`], puis `after` une fois tout lu et tout publié, mais **avant** de publier
/// `progress().complete` : sur un échec de `after`, les entrées restent publiées et l'index
/// n'est jamais vu complet.
///
/// Les observateurs (voir [`crate::PacketObserver`]) reçoivent chaque événement du scanner après son
/// traitement par l'indexeur, `publish` après chaque publication de l'index, `finish` après la
/// publication finale et avant `complete`, `abort` sur toute fin anticipée (C10).
#[allow(clippy::too_many_arguments)]
fn index_then(
    src: &dyn ReadAt,
    start: u64,
    out: &TsIndex,
    opts: &IndexOptions,
    sink: &mut dyn IndexSink,
    cancel: &AtomicBool,
    after: AfterIndex,
    observers: &mut [Box<dyn PacketObserver>],
) -> Result<(), IndexError> {
    // Fin de passe signalée dans tous les cas, panique comprise (après `complete`).
    struct Ended<'a>(&'a TsIndex);
    impl Drop for Ended<'_> {
        fn drop(&mut self) {
            self.0.end_pass();
        }
    }
    let _ended = Ended(out);
    let mut obs = Observers::new(observers, opts);
    let r = index_pass(src, start, out, opts, sink, cancel, after, &mut obs);
    if let Err(e) = &r {
        let status = if matches!(e, IndexError::Cancelled) {
            RunStatus::Cancelled
        } else {
            RunStatus::Failed
        };
        // Sans effet si l'analyse est déjà close (contrôle de fin en échec).
        let _ = sink.end_syntax(status, 0);
        obs.abort(status_of(e));
        if matches!(e, IndexError::Cancelled) {
            out.cancelled.store(true, Ordering::SeqCst);
        }
    }
    r
}

/// Arrêt anticipé sur annulation ou lecture : préfixe stable publié au mieux (la base peut être
/// déjà supprimée : son erreur passe après celle de l'arrêt), aux observateurs aussi, puis
/// l'erreur. Sur une erreur de lecture, les messages déjà émis sont aussi validés (le rapport
/// d'un fichier tronqué reste complet), et tout ce que la passe a envoyé à la base (unités,
/// horizon, images), quel que soit le puits : au retour, la base ne change plus, deux requêtes
/// successives lisent le même état (Tâche 9b) ; sur une annulation, ils partent au `Drop` du
/// puits, sans attente de leur validation.
fn halt(
    ix: &mut Indexer<'_>,
    obs: &mut Observers<'_>,
    sink: &mut dyn IndexSink,
    done: u64,
    e: IndexError,
) -> IndexError {
    if ix.publish(false, done).is_ok() {
        obs.publish(ix.out, done);
    }
    ix.flush_syntax(sink);
    if !matches!(e, IndexError::Cancelled) {
        let _ = sink.flush();
        // Puits sans base (`index`) : son `flush` ne valide rien. Erreur de la base : rendue
        // par toute opération suivante sur elle.
        let _ = ix.store().flush();
    }
    e
}

// Boucle de la passe en un seul endroit (contrôles, lecture, reprise, fin).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn index_pass(
    src: &dyn ReadAt,
    start: u64,
    out: &TsIndex,
    opts: &IndexOptions,
    sink: &mut dyn IndexSink,
    cancel: &AtomicBool,
    after: AfterIndex,
    obs: &mut Observers<'_>,
) -> Result<(), IndexError> {
    if let Some(e) = sink.take_failure() {
        return Err(IndexError::Store(e));
    }
    let guarded = Guarded::new(src);
    let format = out.format();
    let mut scanner = PacketScanner::new(&guarded, format, start, None).with_block(opts.chunk_size);
    let mut ix = Indexer::new(out, opts.syntax, &opts.discontinuities)
        .with_soft_boundaries(&opts.soft_boundaries);
    let mut checks = Checks::new(start, opts);
    let mut done = start;
    let observed = obs.wants_events();
    let mut held = BadSyncRun::new(format.size() as u64);
    // 1er créneau de la suite en cours.
    let mut run = None;
    #[cfg(feature = "test-hooks")]
    let mut first_check = true;
    loop {
        // Tests à chaque bloc et tous les `PUBLISH_CHECK_PACKETS` créneaux (bloc long à lire).
        if checks.due(done) {
            #[cfg(feature = "test-hooks")]
            {
                use crate::test_hooks::{HoldPoint, armed, at};
                if std::mem::take(&mut first_check) {
                    at(src.len(), HoldPoint::FirstCheck, None);
                } else if armed(src.len(), HoldPoint::Published) {
                    // Crochet armé (tests seulement) : publication forcée à chaque point de
                    // contrôle, hors de la cadence d'horloge `publish_every`, pour que la
                    // retenue tombe sur une position fixée par les données.
                    ix.publish(false, done)?;
                    obs.publish(out, done);
                    sink.syntax_progress(done);
                    if out.read().videos.iter().any(|v| v.published() > 0) {
                        at(src.len(), HoldPoint::Published, Some(cancel));
                    }
                }
            }
            if out.store.is_discarded() {
                return Err(IndexError::Store(StoreError::Discarded));
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(halt(&mut ix, obs, sink, done, IndexError::Cancelled));
            }
            obs.checkpoint(out, done);
            if checks.publish_due() {
                ix.publish(false, done)?;
                obs.publish(out, done);
                sink.syntax_progress(done);
            }
        }
        // Chaque créneau, faux compris : les créneaux `BadSync` sont gardés jusqu'à la fin de
        // leur suite, qui décide s'ils sont lus (D13).
        let step_result = scanner.next_event(sink).map(|ev| {
            ev.map(|ev| {
                checks.slot();
                match &ev {
                    ScanEvent::Packet(p) => {
                        let first = run.take();
                        let slots = held.end_before(p.offset);
                        if let Some(first) = first.filter(|_| slots.is_empty()) {
                            ix.losses.unreadable(first);
                        }
                        for slot in slots {
                            ix.held_slot(slot, sink)?;
                        }
                        held.clear();
                        done = p.offset + format.tail() as u64;
                        ix.packet(p, sink)?;
                    }
                    ScanEvent::BadSync { offset, index, raw } => {
                        run.get_or_insert(*index);
                        held.push(HeldSlot {
                            offset: *offset,
                            index: *index,
                            raw: **raw,
                        });
                    }
                    ScanEvent::BadAdaptation { index, .. } => {
                        ix.losses.unreadable(run.take().unwrap_or(*index));
                        held.clear();
                    }
                    ScanEvent::Resync { resumed, index, .. } => {
                        if let Some(first) = run.take() {
                            ix.losses.unreadable(first);
                        }
                        held.clear();
                        ix.losses
                            .note(None, index.saturating_sub(1), *index, *resumed);
                        for track in ix.tracks.iter_mut().flatten() {
                            track.gate.stream_loss(*resumed, *index);
                        }
                    }
                }
                if observed {
                    obs.event(&ev);
                }
                Ok::<(), StoreError>(())
            })
        });
        // Lecture en échec (fin de données courte comprise) : reprise là où la source
        // l'indique (segment perdu sauté, discontinuité déclarée à la reprise), sinon arrêt.
        let failed = match step_result {
            Ok(Some(r)) => {
                r?;
                ix.flush_syntax(sink);
                continue;
            }
            Ok(None) => guarded.take_failure(),
            Err(e) => Some((guarded.take_failed_at().unwrap_or(done), e)),
        };
        let Some((at, e)) = failed else { break };
        let Some(at) = guarded.resume(at, &e) else {
            return Err(halt(&mut ix, obs, sink, done, IndexError::Io(e)));
        };
        held.clear();
        scanner.restart(at);
    }
    // Annulation demandée après le dernier point de contrôle (par un observateur qui y a vu la
    // borne de l'espace de travail, ou pendant la fin du flux) : arrêt comme au cours de la
    // passe, jamais un index complet.
    if cancel.load(Ordering::Relaxed) {
        return Err(halt(&mut ix, obs, sink, done, IndexError::Cancelled));
    }
    ix.finish(sink);
    ix.flush_syntax(sink);
    let checked = after();
    let stored = ix.publish(true, src.len()).and_then(|()| {
        if checked.is_ok() {
            obs.finish(out, src.len());
        }
        ix.complete(sink, checked.is_ok(), src.len())
    });
    #[cfg(feature = "test-hooks")]
    if checked.is_ok() && stored.is_ok() {
        crate::test_hooks::at(src.len(), crate::test_hooks::HoldPoint::AfterComplete, None);
    }
    // Le contrôle de fin (`Io(Modified)`…) est l'erreur principale : une erreur de la base qui
    // le suit ne la masque pas (elle reste rendue par toute opération suivante sur la base).
    checked.map_err(IndexError::Io)?;
    stored.map_err(IndexError::Store)
}

/// Indexation en tâche de fond (fil `ma-index`). L'abandon du handle annule puis attend la fin
/// du fil ([`crate::TsFile`], lui, ne l'attend jamais).
pub struct IndexHandle {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(), IndexError>>>,
    /// Issue du fil, relevée par [`IndexHandle::settle`] avant `join`.
    outcome: Option<Result<(), IndexError>>,
    spawn_error: Option<IoError>,
}

/// Lance [`index`] sur un fil `ma-index`.
#[must_use]
pub fn spawn_index(
    src: Arc<dyn ReadAt>,
    start: u64,
    out: Arc<TsIndex>,
    opts: IndexOptions,
    sink: Box<dyn MessageSink>,
) -> IndexHandle {
    spawn_index_observed(src, start, out, opts, sink, Vec::new())
}

/// Comme [`spawn_index`], avec des observateurs branchés dans la passe (voir
/// [`crate::PacketObserver`]) : sur une source quelconque (en mémoire, bridée…), ce que
/// [`crate::TsFile::start_observed`] fait sur un fichier.
#[must_use]
pub fn spawn_index_observed(
    src: Arc<dyn ReadAt>,
    start: u64,
    out: Arc<TsIndex>,
    opts: IndexOptions,
    sink: Box<dyn MessageSink>,
    observers: Vec<Box<dyn PacketObserver>>,
) -> IndexHandle {
    spawn_index_then(
        src,
        start,
        out,
        opts,
        OwnedSink::Plain(sink),
        Box::new(|| Ok(())),
        observers,
    )
}

/// Contrôle lancé sur le fil d'indexation après une indexation complète.
pub(crate) type AfterIndex = Box<dyn FnOnce() -> Result<(), IoError> + Send>;

/// Comme [`spawn_index`], avec `after` sur le même fil si l'indexation est allée au bout, avant
/// que l'index soit publié complet ; son erreur devient celle de l'indexation et l'index n'est
/// alors jamais vu complet (`open_progressive` y contrôle l'identité du fichier, comme `open`).
pub(crate) fn spawn_index_then(
    src: Arc<dyn ReadAt>,
    start: u64,
    out: Arc<TsIndex>,
    opts: IndexOptions,
    mut sink: OwnedSink,
    after: AfterIndex,
    observers: Vec<Box<dyn PacketObserver>>,
) -> IndexHandle {
    let cancel = opts
        .cancel
        .clone()
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let flag = cancel.clone();
    let index = Arc::clone(&out);
    // Fil qui ne démarre pas : la fermeture est lâchée, le garde prévient les observateurs.
    let mut pending = PendingObservers(observers);
    let spawned = std::thread::Builder::new()
        .name("ma-index".into())
        .spawn(move || {
            let mut observers = pending.take();
            let r = index_then(
                &*src,
                start,
                &out,
                &opts,
                &mut sink,
                &flag,
                after,
                &mut observers,
            );
            // Arrêt sur annulation (fermeture, borne de l'espace de travail) : une fois les
            // messages du puits envoyés, le journal `-wal` est tronqué comme à la fin
            // (WORK.MAX.01) ; sans effet sur une base supprimée.
            if matches!(r, Err(IndexError::Cancelled)) {
                drop(sink);
                let _ = out.store().index_done();
            }
            r
        });
    let (thread, spawn_error) = match spawned {
        Ok(t) => (Some(t), None),
        Err(e) => {
            index.end_pass();
            (None, Some(IoError::Os(e)))
        }
    };
    IndexHandle {
        cancel,
        thread,
        outcome: None,
        spawn_error,
    }
}

/// Copie d'une erreur d'indexation (rendue par `TsFile::wait_first_frame`, gardée pour `join`) :
/// à l'identique, sauf une erreur du système (genre et texte gardés) et une erreur SQLite
/// (rendue comme erreur d'entrée-sortie de même texte).
fn reissue(e: &IndexError) -> IndexError {
    let os = |e: &std::io::Error| std::io::Error::new(e.kind(), e.to_string());
    match e {
        IndexError::Cancelled => IndexError::Cancelled,
        IndexError::Io(io) => IndexError::Io(match io {
            IoError::Truncated {
                expected_len,
                actual_len,
            } => IoError::Truncated {
                expected_len: *expected_len,
                actual_len: *actual_len,
            },
            IoError::Modified => IoError::Modified,
            IoError::InvalidData(s) => IoError::InvalidData(s),
            IoError::Os(e) => IoError::Os(os(e)),
            IoError::Net { kind, url } => IoError::Net {
                kind: kind.clone(),
                url: url.clone(),
            },
        }),
        IndexError::Store(s) => IndexError::Store(match s {
            StoreError::Sqlite(e) => StoreError::Io(std::io::Error::other(e.to_string())),
            StoreError::Io(e) => StoreError::Io(os(e)),
            StoreError::WriterStopped => StoreError::WriterStopped,
            StoreError::WriterFailed(e) => StoreError::WriterFailed(Arc::clone(e)),
            StoreError::FrameIndexOverflow => StoreError::FrameIndexOverflow,
            StoreError::Discarded => StoreError::Discarded,
            StoreError::UnsafeWorkDir(m) => StoreError::UnsafeWorkDir(m.clone()),
            StoreError::BadRowLength { len, row_len } => StoreError::BadRowLength {
                len: *len,
                row_len: *row_len,
            },
            StoreError::SearchUnavailable => StoreError::SearchUnavailable,
            StoreError::MissingFrameRow { track, idx } => StoreError::MissingFrameRow {
                track: *track,
                idx: *idx,
            },
            StoreError::Busy => StoreError::Busy,
            StoreError::WorkspaceFull => StoreError::WorkspaceFull,
        }),
    }
}

impl IndexError {
    /// Copie de l'erreur (`IndexError` n'est pas `Clone`) : à l'identique, sauf une erreur du
    /// système (genre et texte gardés) et une erreur SQLite (rendue comme erreur d'entrée-sortie
    /// de même texte). Sert aux fichiers ouverts qui rendent l'erreur d'un fil fini à plusieurs
    /// appelants (`wait_first_frame`, puis `join`).
    #[must_use]
    pub fn reissue(&self) -> IndexError {
        reissue(self)
    }
}

impl IndexHandle {
    /// Demande l'arrêt ; l'indexation s'arrête au bloc suivant.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Drapeau d'annulation partagé avec le fil.
    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// Vrai si le fil d'indexation est terminé (ou n'a pas démarré) : `join` ne bloque plus.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Attend la fin de l'indexation.
    ///
    /// # Errors
    /// Celle de [`index`] ; un fil qui n'a pas pu démarrer donne `Io(Os)`, un fil qui a paniqué
    /// `Io(InvalidData(IoError::INDEX_PANIC))`.
    pub fn join(mut self) -> Result<(), IndexError> {
        self.wait()
    }

    /// Relève l'issue d'un fil terminé (sans bloquer) ; rend une copie de son erreur.
    pub(crate) fn settle(&mut self) -> Option<IndexError> {
        if self.outcome.is_none() && self.is_finished() {
            self.outcome = Some(self.reap());
        }
        match &self.outcome {
            Some(Err(e)) => Some(reissue(e)),
            _ => None,
        }
    }

    /// Issue du fil, attendue s'il le faut ; une copie reste pour les appels suivants (`join`
    /// puis `wait_first_frame` rendent la même erreur).
    pub(crate) fn wait(&mut self) -> Result<(), IndexError> {
        let r = match self.outcome.take() {
            Some(r) => r,
            None => self.reap(),
        };
        self.outcome = Some(match &r {
            Ok(()) => Ok(()),
            Err(e) => Err(reissue(e)),
        });
        r
    }

    fn reap(&mut self) -> Result<(), IndexError> {
        if let Some(e) = self.spawn_error.take() {
            return Err(IndexError::Io(e));
        }
        match self.thread.take() {
            Some(t) => t.join().unwrap_or(Err(IndexError::Io(PANICKED))),
            None => Ok(()),
        }
    }

    /// Annule et lâche le fil sans l'attendre (il s'arrête au bloc suivant, ou dès que la base
    /// supprimée refuse son envoi).
    pub(crate) fn detach(&mut self) {
        self.cancel();
        self.thread = None;
    }
}

impl Drop for IndexHandle {
    fn drop(&mut self) {
        self.cancel();
        let _ = self.wait();
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
mod tests {
    use super::*;
    use crate::bad_sync::MAX_BAD_SYNC_RUN;
    use crate::pes::MAX_AU_BYTES;
    use crate::read_es;
    use crate::testutil::{AfSpec, packet, pat, pes_bytes, pes_packets, pmt, psi_packets};
    use ma_bits::BitWriter;
    use ma_core::{LostCount, LostStart, LostWhy, ParamKind, Pcr, PictureType, RapKind, VecSink};
    use ma_io::testing::MemSource;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    const SH: [u8; 9] = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
    const SEQ_EXT: [u8; 7] = [0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
    const SLICE: [u8; 4] = [0x01, 0x2B, 0x7E, 0x7F];
    const PMT_PID: u16 = 0x1000;

    /// Historique des déclarations sous une PAT hostile (10 000 programmes, deux jeux
    /// disjoints alternés, flux changeant à chaque génération) : coût de chaque suivi en
    /// O(P log P), mémoire bornée par `MAX_DECLARED`. Avant le correctif (recherche linéaire
    /// par programme et différence quadratique), ce test durait des heures.
    #[ma_trace::covers("SEG.DISC.02")]
    #[test]
    fn declarations_bounded_with_many_programs() {
        const P: u16 = 10_000;
        let t0 = std::time::Instant::now();
        let mut d = Declarations::default();
        for g in 0..300u16 {
            let base = (g % 2) * P;
            d.follow_programs(
                (base..base + P).map(|n| (n, vec![(0x100 + g % 3, true), (0x200, false)])),
                u64::from(g) * 188,
            );
        }
        assert!(d.stored <= MAX_DECLARED, "{}", d.stored);
        assert!(d.stored > MAX_DECLARED - 4, "{}", d.stored);
        assert!(
            d.programs
                .values()
                .all(|l| l.len() <= MAX_EPOCHS_PER_PROGRAM)
        );
        assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
        // Avant le plafond : programme 0 présent à la génération 0, retiré (entrée vide) à la 1.
        assert_eq!(d.program_of_video_at(0x100, 0), Some(0));
        assert!(d.retired(0, 0x100, 188));
        assert!(!d.retired(0, 0x100, 0));
        assert_eq!(d.program_of_video_at(0x101, 188), Some(P));
    }

    /// Descripteurs par position : une plage qui en voit deux versions n'en a aucune, un PID retiré
    /// puis revenu se voit, l'historique plein ne rend plus rien.
    #[ma_trace::covers("VCONF.SYS.02")]
    #[test]
    fn descriptors_follow_the_position() {
        const PID: u16 = 0x100;
        let level = |level_idc| VideoDescriptors {
            avc: Some(ma_core::descriptors::AvcDescriptor {
                profile_idc: 100,
                constraints: 0,
                level_idc,
                still_present: false,
                picture_24_hour: false,
                frame_packing_sei_not_present: false,
            }),
            ..VideoDescriptors::default()
        };
        let mut h = DescriptorHistory::default();
        let on = |d| BTreeMap::from([(PID, d)]);
        h.apply(&on(level(40)), 100);
        h.apply(&on(level(40)), 200);
        h.apply(&on(level(41)), 300);
        h.apply(&BTreeMap::new(), 400);
        h.apply(&on(level(41)), 500);
        for (from, to, want) in [
            (0, 50, Some(level(40))),
            (100, 299, Some(level(40))),
            (299, 300, None),
            (300, 399, Some(level(41))),
            (350, 600, Some(level(41))),
            (400, 450, None),
        ] {
            assert_eq!(h.only(PID, from, to), want, "{from}..={to}");
        }
        for (from, to, want) in [(100, 399, false), (350, 600, true), (500, 600, false)] {
            assert_eq!(h.dropped(PID, from, to), want, "{from}..={to}");
        }
        assert_eq!(h.only(PID + 1, 0, 600), None);
        for i in 0..=MAX_DESCRIPTOR_CHANGES as u64 {
            h.apply(&on(level(40 + (i % 2) as u8)), 1_000 + i);
        }
        assert_eq!(h.stored, MAX_DESCRIPTOR_CHANGES);
        let end = h.unknown_from.unwrap();
        assert!(h.only(PID, end - 1, end - 1).is_some());
        assert_eq!(h.only(PID, end, end), None);
        assert!(h.dropped(PID, end, end));
    }

    /// Descripteurs de timing : suivis à part, un changement n'en fait pas un des descripteurs vidéo.
    #[test]
    fn timing_descriptors_follow_apart() {
        use ma_core::descriptors::StdDescriptor;
        const PID: u16 = 0x100;
        let std = |leak_valid| TimingDescriptors {
            std: Some(StdDescriptor { leak_valid }),
            ..TimingDescriptors::default()
        };
        let table = |timing| TsStructure {
            format: PacketFormat::Ts188,
            ts_id: None,
            has_cat: false,
            programs: vec![crate::Program {
                number: 1,
                pmt_pid: 0x1000,
                pcr_pid: None,
                service: None,
                streams: vec![EsInfo {
                    pid: PID,
                    stream_type: 2,
                    kind: crate::StreamKind::Video(Some(Codec::Mpeg2)),
                    carries_pcr: false,
                    analysed: true,
                    id3: false,
                    video: VideoDescriptors::default(),
                    timing,
                }],
            }],
        };
        let mut video = DescriptorHistory::default();
        let mut timing = DescriptorHistory::default();
        for (at, d) in [(100, std(true)), (300, std(false))] {
            video.follow(&table(d), at, |s| s.video);
            timing.follow(&table(d), at, |s| s.timing);
        }
        assert_eq!(video.only(PID, 0, 400), Some(VideoDescriptors::default()));
        assert_eq!(timing.only(PID, 0, 400), None);
        assert_eq!(timing.only(PID, 0, 299), Some(std(true)));
        assert_eq!(timing.only(PID, 300, 400), Some(std(false)));
    }

    fn unit(bytes: &[u8]) -> Vec<u8> {
        let mut v = vec![0, 0, 1];
        v.extend_from_slice(bytes);
        v
    }

    fn gop() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(25, 0x0800);
        w.u(1, 1);
        w.u(1, 0);
        w.u(5, 0);
        let mut v = vec![0xB8];
        v.extend(w.finish());
        v
    }

    fn picture(pct: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(10, 5);
        w.u(3, pct);
        w.u(16, 0xFFFF);
        if pct >= 2 {
            w.u(4, 7);
        }
        if pct == 3 {
            w.u(4, 7);
        }
        let mut v = vec![0x00];
        v.extend(w.finish());
        v
    }

    fn pce(structure: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(4, 8);
        w.u(16, 0xFFFF);
        w.u(2, 0);
        w.u(2, structure);
        w.u(8, 0x80);
        let mut v = vec![0xB5];
        v.extend(w.finish());
        v
    }

    /// AU MPEG-2 : I (1) précédée de SH, extension de séquence et GOP fermé, ou P (2) ;
    /// `structure` : 1 champ haut, 2 champ bas, 3 image entière.
    fn au(pct: u64, structure: u64) -> Vec<u8> {
        let mut v = Vec::new();
        if pct == 1 {
            v.extend(unit(&SH));
            v.extend(unit(&SEQ_EXT));
            v.extend(unit(&gop()));
        }
        v.extend(unit(&picture(pct)));
        v.extend(unit(&pce(structure)));
        v.extend(unit(&SLICE));
        v.extend([0x55; 300]);
        v
    }

    /// Flux TS en construction (compteurs de continuité par PID).
    #[derive(Default)]
    struct Ts {
        packets: Vec<[u8; 188]>,
        cc: BTreeMap<u16, u8>,
    }

    impl Ts {
        fn next_cc(&mut self, pid: u16, n: usize) -> u8 {
            let cc = self.cc.entry(pid).or_insert(0);
            let first = *cc;
            *cc = cc.wrapping_add(n as u8) & 0x0F;
            first
        }

        fn psi(&mut self, pid: u16, section: &[u8]) {
            let cc = self.next_cc(pid, 0);
            let p = psi_packets(pid, section, cc);
            self.next_cc(pid, p.len());
            self.packets.extend(p);
        }

        /// PAT (programme 1 → `PMT_PID`) et PMT `version` : `pcr`, flux MPEG-2 `video`.
        fn tables(&mut self, version: u8, pcr: u16, video: u16) {
            self.psi(0, &pat(1, 0, &[(1, PMT_PID)]));
            self.psi(PMT_PID, &pmt(1, version, pcr, &[], &[(0x02, video, &[])]));
        }

        fn pes(&mut self, pid: u16, pts: u64, es: &[u8], first_len: usize) {
            let cc = self.next_cc(pid, 0);
            let p = pes_packets(pid, cc, &pes_bytes(Some(pts), None, es), first_len);
            self.next_cc(pid, p.len());
            self.packets.extend(p);
        }

        fn bytes(&self) -> Vec<u8> {
            self.packets.iter().flatten().copied().collect()
        }
    }

    /// Indexation en `SyntaxLevel::Full` (fautes de syntaxe rendues dans `sink`).
    fn run(data: Vec<u8>) -> (TsIndex, VecSink, Result<(), IndexError>, MemSource) {
        let src = MemSource::new(data);
        let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
        let mut sink = VecSink::default();
        let r = index(
            &src,
            0,
            &out,
            &IndexOptions {
                syntax: SyntaxLevel::Full,
                ..IndexOptions::default()
            },
            &mut sink,
            &AtomicBool::new(false),
        );
        (out, sink, r, src)
    }

    fn all(idx: &TsIndex, pid: u16) -> Vec<(FrameEntry, AuInfo)> {
        let n = idx.with_video(pid, VideoIndex::published).unwrap_or(0);
        (0..n)
            .map(|d| {
                let e = idx.with_video(pid, |v| v.entry(d)).flatten().unwrap();
                (e, idx.au(pid, d).unwrap().unwrap())
            })
            .collect()
    }

    #[test]
    fn au_info_is_compact() {
        // Rendu à la demande, jamais gardé par image : seule l'entrée stockée compte.
        assert!(size_of::<AuInfo>() <= 144, "{}", size_of::<AuInfo>());
        // Entrée stockée (AuInfo + FrameEntry compactés) : sous 96 octets.
        assert!(size_of::<Record>() <= 96, "{}", size_of::<Record>());
        // Entrée en attente de publication (07 §6.5 : 80 octets avant M8f, 88 avant M8f-bis).
        assert_eq!(size_of::<Record>(), 96);
    }

    /// `Debug` d'une image sans début perdu : le texte dérivé d'avant les champs d'intégrité.
    #[test]
    fn debug_is_unchanged_for_a_whole_picture() {
        fn before(au: &AuInfo) -> String {
            #[derive(Debug)]
            #[expect(dead_code, reason = "lus par `Debug` seulement")]
            struct AuInfo {
                start: EsPos,
                end: EsPos,
                size: u32,
                pts: i64,
                pts_raw: i64,
                dts: Option<i64>,
                pts_estimated: bool,
                damaged: bool,
                params: ParamSet,
                pes_packet: u64,
                packet_index: u64,
                nal_type: u8,
                fields: u8,
                captions: bool,
                random_access: Option<bool>,
                ends: AuEnds,
                stamps: StampFlags,
                display_fields: u8,
                packet_span: u32,
            }
            format!(
                "{:?}",
                AuInfo {
                    start: au.start,
                    end: au.end,
                    size: au.size,
                    pts: au.pts,
                    pts_raw: au.pts_raw,
                    dts: au.dts,
                    pts_estimated: au.pts_estimated,
                    damaged: au.damaged,
                    params: au.params,
                    pes_packet: au.pes_packet,
                    packet_index: au.packet_index,
                    nal_type: au.nal_type,
                    fields: au.fields,
                    captions: au.captions,
                    random_access: au.random_access,
                    ends: au.ends,
                    stamps: au.stamps,
                    display_fields: au.display_fields,
                    packet_span: au.packet_span,
                }
            )
        }
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        ts.pes(PID, 3600, &au(1, 3), 5);
        ts.pes(PID, 7200, &au(1, 3), 5);
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        let (_, whole) = all(&idx, PID)[0];
        assert_eq!(whole.integrity, Integrity::Whole);
        let plain = [
            whole,
            AuInfo {
                damaged: true,
                integrity: Integrity::Damaged,
                reference: !whole.reference,
                ..whole
            },
            AuInfo {
                dts: None,
                pts_estimated: true,
                pts_source: StampSource::Estimated,
                ..whole
            },
        ];
        for au in &plain {
            assert_eq!(format!("{au:?}"), before(au));
        }
        let lost = AuInfo {
            integrity: Integrity::StartLost(LostStart {
                why: LostWhy::Nothing,
                count: LostCount::One,
                packets: None,
            }),
            pts_source: StampSource::Unknown,
            dts_estimated: Some(5),
            depends_on: Some(DependsOn::Picture(2)),
            ..whole
        };
        let text = format!("{lost:?}");
        for part in [
            "integrity: StartLost(",
            "pts_source: Unknown",
            "dts_estimated: 5",
            "depends_on: Picture(2)",
        ] {
            assert!(text.contains(part), "{part} : {text}");
        }
    }

    /// En-tête PES réparti sur deux paquets : l'AU est ancrée au 1er, son dernier octet est dans le
    /// 2e ou le 3e.
    #[test]
    fn packet_span_with_a_split_pes_header() {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let short = au(1, 3)[..120].to_vec();
        ts.pes(PID, 3600, &short, 5);
        ts.pes(PID, 7200, &au(1, 3)[..300], 5);
        ts.pes(PID, 10800, &short, 184);
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, PID);
        // (paquets jusqu'au dernier octet, écart des positions de début et de fin).
        let got: Vec<(u32, u64)> = e
            .iter()
            .map(|(_, a)| (a.packet_span, a.end.packet_offset - a.start.packet_offset))
            .collect();
        assert_eq!(got, [(1, 0), (2, 2 * 188), (0, 0)]);
    }

    #[test]
    fn field_pairs_make_one_entry() {
        const PID: u16 = 0x100;
        // (type, structure, PTS) : paire I, image P, paire P, champ haut seul, image P, paire I.
        let aus = [
            (1, 1, 3600),
            (2, 2, 5400),
            (2, 3, 7200),
            (2, 1, 10800),
            (2, 2, 12600),
            (2, 1, 14400),
            (2, 3, 18000),
            (1, 1, 21600),
            (2, 2, 23400),
        ];
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let bytes: Vec<Vec<u8>> = aus.iter().map(|&(t, s, _)| au(t, s)).collect();
        for (a, b) in aus.iter().zip(&bytes) {
            ts.pes(PID, a.2, b, 184);
        }
        let (idx, _, r, src) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, PID);
        let fields: Vec<u8> = e.iter().map(|(_, a)| a.fields).collect();
        assert_eq!(fields, [2, 1, 2, 1, 1, 2]);
        let shown: Vec<u8> = e.iter().map(|(_, a)| a.display_fields).collect();
        assert_eq!(shown, [2, 2, 2, 1, 2, 2]);
        let pts: Vec<i64> = e.iter().map(|(f, _)| f.pts).collect();
        assert_eq!(pts, [3600, 7200, 10800, 14400, 18000, 21600]);
        let closed = RapKind::Intra { closed_gop: true };
        assert_eq!(e[0].0.rap, closed);
        assert_eq!(e[5].0.rap, closed);
        assert_eq!(e[0].0.picture, PictureType::I);
        // L'entrée couvre les deux champs : relecture = concaténation.
        let groups: [&[usize]; 6] = [&[0, 1], &[2], &[3, 4], &[5], &[6], &[7, 8]];
        let mut buf = Vec::new();
        for ((_, a), g) in e.iter().zip(groups) {
            let want: Vec<u8> = g.iter().flat_map(|&i| bytes[i].clone()).collect();
            read_es(&src, PacketFormat::Ts188, PID, a.start, a.end, &mut buf).unwrap();
            assert_eq!(buf, want);
            assert_eq!(a.size as usize, want.len());
        }
        // Total tenu par l'index : la somme des tailles des entrées publiées.
        let total: u64 = e.iter().map(|(_, a)| u64::from(a.size)).sum();
        assert_eq!(idx.with_video(PID, VideoIndex::es_bytes), Some(total));
    }

    #[test]
    fn pes_header_across_packets_rereads_exactly() {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let bytes: Vec<Vec<u8>> = (0..6)
            .map(|i| au(if i % 3 == 0 { 1 } else { 2 }, 3))
            .collect();
        for (i, b) in bytes.iter().enumerate() {
            // En-tête PES (14 octets) réparti sur deux paquets pour une AU sur deux.
            ts.pes(
                PID,
                3600 * (i as u64 + 1),
                b,
                if i % 2 == 0 { 5 } else { 184 },
            );
        }
        let (idx, _, r, src) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, PID);
        assert_eq!(e.len(), 6);
        let mut buf = Vec::new();
        for ((_, a), want) in e.iter().zip(&bytes) {
            read_es(&src, PacketFormat::Ts188, PID, a.start, a.end, &mut buf).unwrap();
            assert_eq!(&buf, want);
        }
    }

    #[test]
    fn pmt_change_starts_new_video_index() {
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        for (i, t) in [1, 2, 2, 1, 2].into_iter().enumerate() {
            ts.pes(0x100, 3600 * (i as u64 + 1), &au(t, 3), 184);
        }
        ts.tables(1, 0x101, 0x101);
        for (i, t) in [1, 2, 2, 1, 2].into_iter().enumerate() {
            ts.pes(0x101, 900_000 + 3600 * i as u64, &au(t, 3), 184);
        }
        // Paquets de l'ancien PID après le changement : ignorés.
        ts.pes(0x100, 7_000_000, &au(1, 3), 184);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(idx.videos(), [(0x100, Codec::Mpeg2), (0x101, Codec::Mpeg2)]);
        let old: Vec<i64> = all(&idx, 0x100).iter().map(|(f, _)| f.pts).collect();
        let new: Vec<i64> = all(&idx, 0x101).iter().map(|(f, _)| f.pts).collect();
        assert_eq!(old, [3600, 7200, 10800, 14400, 18000]);
        assert_eq!(new, [900_000, 903_600, 907_200, 910_800, 914_400]);
        let s = idx.structure();
        assert_eq!(s.programs[0].streams[0].pid, 0x101);
        assert!(sink.messages.iter().any(|m| m.id == "ts-pmt-changed"));
    }

    #[test]
    fn pcr_samples_follow_pcr_pids() {
        const PCR_PID: u16 = 0x1FF0;
        let mut ts = Ts::default();
        ts.tables(0, PCR_PID, 0x100);
        let top = (1u64 << 33) - 10;
        let first = ts.packets.len() as u64;
        for (i, (base, disc)) in [(top, false), (5, false), (100, true)]
            .into_iter()
            .enumerate()
        {
            let af = AfSpec {
                discontinuity: disc,
                random_access: false,
                pcr: Some(Pcr { base, ext: 7 }),
            };
            ts.packets
                .push(packet(PCR_PID, false, i as u8, Some(af), &[]));
        }
        ts.pes(0x100, 3600, &au(1, 3), 184);
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        let p = idx.store().pcrs(PCR_PID, 0, u64::MAX).unwrap();
        let wrap = 1i64 << 33;
        let ticks = |b: i64| b * 300 + 7;
        assert_eq!(
            p.iter().map(|s| s.pcr).collect::<Vec<_>>(),
            [ticks(wrap - 10), ticks(wrap + 5), ticks(100)]
        );
        assert_eq!(
            p.iter().map(|s| s.discontinuity).collect::<Vec<_>>(),
            [false, false, true]
        );
        assert_eq!(p[0].packet_index, first);
        assert_eq!(p[0].offset, p[0].packet_index * 188);
        assert_eq!(idx.store().pcrs(0x100, 0, u64::MAX).unwrap(), []);
    }

    #[test]
    fn oversized_au_is_skipped_with_a_message() {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        ts.pes(PID, 3600, &au(1, 3), 184);
        let mut big = au(2, 3);
        big.resize(MAX_AU_BYTES + 1000, 0x55);
        ts.pes(PID, 7200, &big, 184);
        ts.pes(PID, 10800, &au(2, 3), 184);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        let pts: Vec<i64> = all(&idx, PID).iter().map(|(f, _)| f.pts).collect();
        assert_eq!(pts, [3600, 10800]);
        // L'image écartée se voit entre ses voisines, et pas ailleurs.
        let at = |i| idx.au(PID, i).unwrap().unwrap().start.packet_offset;
        assert!(idx.video_dropped_between(PID, at(0), at(1)));
        assert!(!idx.video_dropped_between(PID, at(0), at(0)));
        assert!(!idx.video_dropped_between(PID, at(1), u64::MAX));
        let m: Vec<_> = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-au-too-large")
            .collect();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].pid, Some(PID));
    }

    // ------------------------------------------------------------ constructeur d'entrées

    fn meta(rap: RapClass, reference: bool, picture: PictureType) -> AuMeta {
        AuMeta {
            rap,
            reference,
            picture,
            ..AuMeta::default()
        }
    }

    /// AU résolue n° `i` (100 octets d'ES, un paquet chacune).
    fn rau(i: u64, pts: Option<u64>, meta: AuMeta) -> ResolvedAu {
        ResolvedAu {
            es_start: i * 100,
            es_end: (i + 1) * 100,
            start: EsPos {
                packet_offset: i * 188,
                skip: 0,
            },
            end: EsPos {
                packet_offset: i * 188,
                skip: 100,
            },
            packet_index: i,
            last_packet: i,
            pes_packet: i * 188,
            pts,
            dts: None,
            stamps: StampFlags::NONE,
            random_access: None,
            loss: None,
            start_lost: None,
            lost_packets: None,
            hole: None,
            unreadable: false,
            alone: false,
            first_cut: None,
            meta,
        }
    }

    /// Champs H.264 de vidéos tout IDR : le 2e champ d'une image et le 1er de la suivante ont le même
    /// `frame_num` et des parités opposées. Un IDR ouvre toujours une image : coupée dans son 1er champ,
    /// la vidéo n'a pas d'entrée de plus.
    #[ma_trace::covers("LOST.PIC.02")]
    #[test]
    fn an_idr_field_always_opens_a_picture() {
        use crate::lost::{CutHead, Gate, Item};
        use ma_es::Field;
        let head = crate::pes::Head {
            bytes: 100,
            packets: 1,
            offset: 0,
            packet: 0,
            end: EsPos {
                packet_offset: 0,
                skip: 100,
            },
            last_packet: 0,
        };
        // Rang du 1er champ lu : 1, le 2e champ de l'image coupée ; 2, le 1er de la suivante.
        for from in [1u64, 2] {
            let mut gate = Gate::new(0);
            gate.cut_head(CutHead {
                why: LostWhy::CaptureStart,
                head,
                unreadable: false,
                loss: None,
            });
            let mut out = Vec::new();
            for i in from..from + 20 {
                let first = i % 2 == 0;
                let rap = if first { RapClass::Idr } else { RapClass::None };
                let meta = AuMeta {
                    frame_num: Some(0),
                    field: if first { Field::Top } else { Field::Bottom },
                    ..meta(rap, true, PictureType::I)
                };
                gate.push(rau(i, Some(1800 * i), meta), &mut out);
            }
            gate.flush(true, &mut out);
            let Some(Item::Head(h)) = out.first() else {
                panic!("tête attendue");
            };
            assert_eq!((h.mate, h.fields), (from == 1, 2), "{from}");
        }
    }

    /// Entrées (décodage) d'un lot.
    fn kinds(b: &Batch) -> Vec<(u32, RapKind, Leading)> {
        b.records
            .iter()
            .map(|r| (r.pres_idx, r.rap_kind(), r.leading))
            .collect()
    }

    #[test]
    fn recovery_waits_for_r_and_spans_presentation() {
        use PictureType::{B, I, P};
        let rec = RapClass::Recovery {
            frame_cnt: 2,
            broken_link: false,
        };
        // (PTS, classe, référence, type) en ordre de décodage.
        let aus = [
            (0, RapClass::Idr, true, I),
            (3, RapClass::None, true, P),
            (9, rec, true, I),
            (6, RapClass::None, false, B),
            (15, RapClass::None, true, P),
            (12, RapClass::None, false, B), // R : [2, 5) compte 2 AU de référence
            (21, RapClass::None, true, P),
            (24, RapClass::Idr, true, I),
            (27, RapClass::None, true, P),
            (30, RapClass::Idr, true, I),
        ];
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let mut feed = |b: &mut EntryBuilder, range: std::ops::Range<usize>| {
            for i in range {
                let (pts, rap, r, t) = aus[i];
                b.push(rau(i as u64, Some(pts), meta(rap, r, t)), &mut sink);
            }
        };
        feed(&mut b, 0..5);
        // Le RAP n° 2 est le dernier vu : rien n'est publiable.
        assert!(b.publish(false).is_none());
        feed(&mut b, 5..8);
        // L = 2 : le point de reprise (R = 5) n'est pas encore dans un préfixe publiable.
        let first = b.publish(false).unwrap();
        assert_eq!(first.records.len(), 2);
        assert_eq!(first.by_pres, [0, 1]);
        assert!(b.publish(false).is_none());
        feed(&mut b, 8..10);
        let second = b.publish(false).unwrap();
        assert_eq!(
            kinds(&second),
            [
                (
                    3,
                    RapKind::Recovery {
                        pres_span: 1,
                        broken_link: false,
                        exact: true
                    },
                    Leading::None
                ),
                (2, RapKind::None, Leading::Skippable),
                (5, RapKind::None, Leading::None),
                (4, RapKind::None, Leading::None),
                (6, RapKind::None, Leading::None),
            ]
        );
        assert_eq!(second.by_pres, [3, 2, 5, 4, 6]);
        let last = b.publish(true).unwrap();
        assert_eq!(last.records.len(), 3);
        assert!(b.publish(true).is_none());
    }

    #[test]
    fn unresolved_recovery_at_the_end_is_max() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let rec = RapClass::Recovery {
            frame_cnt: 100,
            broken_link: false,
        };
        b.push(rau(0, Some(0), meta(rec, true, PictureType::I)), &mut sink);
        for i in 1..4 {
            b.push(
                rau(i, Some(i * 10), meta(RapClass::None, true, PictureType::P)),
                &mut sink,
            );
        }
        b.push(
            rau(4, Some(40), meta(RapClass::Idr, true, PictureType::I)),
            &mut sink,
        );
        b.push(
            rau(5, Some(50), meta(RapClass::Idr, true, PictureType::I)),
            &mut sink,
        );
        // Le point de reprise bloque la publication (non résolu).
        assert!(b.publish(false).is_none());
        let all = b.publish(true).unwrap();
        assert_eq!(
            all.records[0].rap_kind(),
            RapKind::Recovery {
                pres_span: u32::MAX,
                broken_link: false,
                exact: true
            }
        );
    }

    #[test]
    fn leading_pictures_follow_the_last_rap() {
        use PictureType::{B, I};
        let cases = [
            (Codec::H264, RapClass::Idr, RapKind::Idr, Leading::Decodable),
            (
                Codec::Mpeg2,
                RapClass::Intra {
                    closed_gop: true,
                    broken_link: false,
                },
                RapKind::Intra { closed_gop: true },
                Leading::Decodable,
            ),
            (
                Codec::Mpeg2,
                RapClass::Intra {
                    closed_gop: false,
                    broken_link: false,
                },
                RapKind::Intra { closed_gop: false },
                Leading::Skippable,
            ),
            (
                Codec::Mpeg2,
                RapClass::Intra {
                    closed_gop: false,
                    broken_link: true,
                },
                RapKind::Bla,
                Leading::Skippable,
            ),
            // ISO/CEI 13818-2 §6.3.8 : GOP fermé, les B de tête ne dépendent que de l'I ;
            // `broken_link` est alors sans effet.
            (
                Codec::Mpeg2,
                RapClass::Intra {
                    closed_gop: true,
                    broken_link: true,
                },
                RapKind::Intra { closed_gop: true },
                Leading::Decodable,
            ),
            (Codec::Hevc, RapClass::Bla, RapKind::Bla, Leading::None),
        ];
        for (codec, class, kind, leading) in cases {
            let mut b = EntryBuilder::new(0x100, codec, 0, None);
            let mut sink = VecSink::default();
            b.push(rau(0, Some(100), meta(class, true, I)), &mut sink);
            b.push(rau(1, Some(50), meta(RapClass::None, false, B)), &mut sink);
            b.push(rau(2, Some(150), meta(RapClass::None, false, B)), &mut sink);
            let all = b.publish(true).unwrap();
            assert_eq!(
                kinds(&all),
                [
                    (1, kind, Leading::None),
                    (0, RapKind::None, leading),
                    (2, RapKind::None, Leading::None)
                ],
                "{codec:?} {class:?}"
            );
        }
        // HEVC : d'après le type de NAL.
        let mut b = EntryBuilder::new(0x100, Codec::Hevc, 0, None);
        let mut sink = VecSink::default();
        b.push(rau(0, Some(100), meta(RapClass::Cra, true, I)), &mut sink);
        for (i, l) in [NalLeading::Skippable, NalLeading::Decodable]
            .into_iter()
            .enumerate()
        {
            let mut m = meta(RapClass::None, false, B);
            m.leading = Some(l);
            b.push(rau(i as u64 + 1, Some(60 + i as u64), m), &mut sink);
        }
        let all = b.publish(true).unwrap();
        let leading: Vec<Leading> = all.records.iter().map(|r| r.leading).collect();
        assert_eq!(
            leading,
            [Leading::None, Leading::Skippable, Leading::Decodable]
        );
    }

    #[test]
    fn estimated_pts_use_the_median_step_and_stay_unique() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let p = |rap| meta(rap, true, PictureType::P);
        // Durée d'image : écarts des PTS triés (3000) et des DTS (= PTS) par image (3000, 3000,
        // 6000 : médiane 3000) ⇒ 3000.
        for (i, pts) in [0, 3000, 6000, 12000, 9000].into_iter().enumerate() {
            let rap = if i == 0 {
                RapClass::Idr
            } else {
                RapClass::None
            };
            b.push(rau(i as u64, Some(pts), p(rap)), &mut sink);
        }
        // DTS estimés sur la grille : 9000 + 3000 = 12000 (PTS déjà vu ⇒ 12001), puis 15000.
        b.push(rau(5, None, p(RapClass::None)), &mut sink);
        b.push(rau(6, None, p(RapClass::None)), &mut sink);
        let all = b.publish(true).unwrap();
        let pts: Vec<(i64, Option<i64>)> =
            all.records.iter().map(|r| (r.pts, r.au().dts)).collect();
        assert_eq!(&pts[5..], [(12001, None), (15000, None)]);
        assert!(all.records[5].au().pts_estimated && !all.records[4].au().pts_estimated);
        assert_eq!(all.records[4].au().dts, Some(9000));
        assert_eq!(sink.messages.len(), 2);
        assert_eq!(sink.messages[0].decode_idx, Some(5));
        // Sans AU précédente : 0.
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        b.push(rau(0, None, p(RapClass::None)), &mut sink);
        assert_eq!(b.publish(true).unwrap().records[0].pts, 0);
    }

    #[test]
    fn dts_follows_pts_across_the_wrap() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let top = (1u64 << 33) - 1000;
        let mut a = rau(0, Some(top), meta(RapClass::Idr, true, PictureType::I));
        a.dts = Some(top - 3600);
        b.push(a, &mut sink);
        let mut a = rau(1, Some(500), meta(RapClass::None, true, PictureType::P));
        a.dts = Some(top - 1000);
        b.push(a, &mut sink);
        let all = b.publish(true).unwrap();
        let wrap = 1i64 << 33;
        let got: Vec<(i64, Option<i64>)> =
            all.records.iter().map(|r| (r.pts, r.au().dts)).collect();
        assert_eq!(
            got,
            [
                (wrap - 1000, Some(wrap - 4600)),
                (wrap + 500, Some(wrap - 2000))
            ]
        );
    }

    #[test]
    fn h264_fields_pair_on_the_same_frame_num() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let field = |f, n, rap| AuMeta {
            field: f,
            frame_num: Some(n),
            ..meta(rap, true, PictureType::I)
        };
        b.push(
            rau(0, Some(0), field(Field::Top, 1, RapClass::Idr)),
            &mut sink,
        );
        b.push(
            rau(1, None, field(Field::Bottom, 1, RapClass::Idr)),
            &mut sink,
        );
        b.push(
            rau(2, Some(3600), field(Field::Top, 2, RapClass::None)),
            &mut sink,
        );
        let damaged = rau(3, Some(5400), field(Field::Bottom, 3, RapClass::None));
        b.push(damaged, &mut sink);
        let mut pair = rau(4, Some(7200), field(Field::Bottom, 4, RapClass::None));
        pair.meta.params = ParamSet::SPS;
        // Trou entre les deux champs : compté à la fin du 1er (`start < trou <= end`).
        pair.loss = Some(0);
        b.push(pair, &mut sink);
        let mut second = rau(5, None, field(Field::Top, 4, RapClass::None));
        second.meta.params = ParamSet::SEI;
        b.push(second, &mut sink);
        b.push(
            rau(6, Some(9000), field(Field::Top, 5, RapClass::None)),
            &mut sink,
        );
        b.flush(&mut sink);
        let all = b.publish(true).unwrap();
        let got: Vec<(u8, i64, u32, bool)> = all
            .records
            .iter()
            .map(|r| (r.fields, r.pts, r.size, r.au().damaged))
            .collect();
        assert_eq!(
            got,
            [
                (2, 0, 200, false),
                (1, 3600, 100, false),
                (1, 5400, 100, false),
                (2, 7200, 200, true),
                (1, 9000, 100, false),
            ]
        );
        assert!(all.records[3].params.contains(ParamSet::SPS));
        assert!(all.records[3].params.contains(ParamSet::SEI));
        assert_eq!(all.records[0].end_packet, 188);
        // Aucun message : la 2e AU d'une paire n'a pas besoin de PTS.
        assert!(sink.messages.iter().all(|m| m.id != "ts-au-no-pts"));
    }

    #[test]
    fn recent_pts_window_is_bounded() {
        let mut r = RecentPts::default();
        r.insert(5);
        r.insert(5);
        for v in 0..(RECENT_PTS as i64 + 10) {
            r.insert(1000 + v);
        }
        assert!(!r.contains(5));
        assert!(r.contains(1000 + RECENT_PTS as i64));
        assert_eq!(r.order.len(), RECENT_PTS);
        assert_eq!(r.count.len(), RECENT_PTS);
        assert_eq!(wrap_diff(5, (1 << 33) - 5), 10);
        assert_eq!(wrap_diff((1 << 33) - 5, 5), -10);
    }

    #[test]
    fn returning_pid_resumes_its_index_and_codec_change_is_ignored() {
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        ts.pes(0x100, 3600, &au(1, 3), 184);
        ts.pes(0x100, 7200, &au(2, 3), 184);
        ts.tables(1, 0x101, 0x101);
        ts.pes(0x101, 90_000, &au(1, 3), 184);
        ts.tables(2, 0x100, 0x100);
        ts.pes(0x100, 10_800, &au(1, 3), 184);
        ts.pes(0x100, 14_400, &au(2, 3), 184);
        // 0x101 revient en H.264 : un PID n'a qu'un index, ce flux n'est pas indexé.
        ts.psi(PMT_PID, &pmt(1, 3, 0x101, &[], &[(0x1B, 0x101, &[])]));
        ts.pes(0x101, 99_000, &[0, 0, 0, 1, 0x09, 0xF0], 184);
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(idx.videos(), [(0x100, Codec::Mpeg2), (0x101, Codec::Mpeg2)]);
        let pts: Vec<i64> = all(&idx, 0x100).iter().map(|(f, _)| f.pts).collect();
        assert_eq!(pts, [3600, 7200, 10_800, 14_400]);
        let e = all(&idx, 0x100);
        assert_eq!(
            e.iter().map(|(f, _)| f.pres_idx).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(all(&idx, 0x101).len(), 1);
        idx.with_video(0x100, |v| {
            assert_eq!((v.pid(), v.codec()), (0x100, Codec::Mpeg2));
            assert_eq!(v.entry(4), None);
            assert_eq!(v.decode_idx_of(4), None);
        });
        assert_eq!(idx.au(0x100, 4).unwrap(), None);
        // PID revenu : nouveau segment, numéroté à la suite.
        let segs: Vec<(u32, u32)> = idx
            .segments(0x100)
            .iter()
            .map(|s| (s.seg, s.first_decode_idx))
            .collect();
        assert_eq!(segs, [(0, 0), (1, 2)]);
        assert!(idx.with_video(0x200, |_| ()).is_none());
    }

    #[test]
    fn oversized_au_of_a_returning_pid_keeps_the_skipped_in_order() {
        let mut big = au(2, 3);
        big.resize(2 * MAX_AU_BYTES + 100_000, 0x55);
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        ts.pes(0x100, 3600, &au(1, 3), 184);
        ts.pes(0x100, 7200, &au(2, 3), 184);
        ts.tables(1, 0x101, 0x101);
        ts.pes(0x101, 90_000, &au(1, 3), 184);
        ts.tables(2, 0x100, 0x100);
        // Écartée sans position connue : son début a quitté la mémoire.
        ts.pes(0x100, 10_800, &big, 184);
        ts.pes(0x100, 14_400, &au(1, 3), 184);
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(all(&idx, 0x100).len(), 3);
        let at = |i| idx.au(0x100, i).unwrap().unwrap().start.packet_offset;
        assert!(!idx.video_dropped_between(0x100, 0, at(1)));
        assert!(idx.video_dropped_between(0x100, at(1), at(2)));
    }

    /// Source qui annonce plus d'octets qu'elle n'en a (lecture courte sans erreur).
    struct Longer(MemSource);

    impl ReadAt for Longer {
        fn len(&self) -> u64 {
            self.0.len() + 10_000
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            self.0.read_at(offset, buf)
        }
    }

    /// Source qui panique.
    struct Panicking;

    impl ReadAt for Panicking {
        fn len(&self) -> u64 {
            1000
        }

        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            panic!("source de test")
        }
    }

    #[test]
    fn short_reads_and_failures_are_errors() {
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        for i in 0..6 {
            ts.pes(
                0x100,
                3600 * (i + 1),
                &au(if i % 2 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        let data = ts.bytes();
        let len = data.len() as u64;
        let src = Longer(MemSource::new(data.clone()));
        let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
        let mut sink = VecSink::default();
        let r = index(
            &src,
            0,
            &out,
            &IndexOptions::default(),
            &mut sink,
            &AtomicBool::new(false),
        );
        assert!(
            matches!(r, Err(IndexError::Io(IoError::Truncated { expected_len, actual_len }))
                if expected_len == len + 10_000 && actual_len == len),
            "{r:?}"
        );
        // AU 0 à 4 vues (I P I P I) : préfixe publié jusqu'à l'I n° 2.
        assert_eq!(all(&out, 0x100).len(), 2);
        // Erreur dès la 1re lecture.
        let src = ma_io::testing::TruncatingSource::new(MemSource::new(data), 0);
        let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
        let r = index(
            &src,
            0,
            &out,
            &IndexOptions::default(),
            &mut sink,
            &AtomicBool::new(false),
        );
        assert!(matches!(r, Err(IndexError::Io(IoError::Truncated { .. }))));
        assert_eq!(out.progress().bytes_done, 0);
        // Fil qui panique : erreur, pas de plantage.
        let out = Arc::new(TsIndex::for_test(PacketFormat::Ts188, 1000));
        let h = spawn_index(
            Arc::new(Panicking),
            0,
            out,
            IndexOptions::default(),
            Box::new(VecSink::default()),
        );
        assert!(matches!(
            h.join(),
            Err(IndexError::Io(IoError::InvalidData(IoError::INDEX_PANIC)))
        ));
        assert!(IndexError::Cancelled.to_string().contains("annul"));
    }

    // ------------------------------------------------------------ correction 1 (R12, R14, R15)

    /// GOP `I P P P P` de PTS `start + 3600 × i`, AU n° `first` et suivantes.
    fn ipppp(b: &mut EntryBuilder, first: u64, start: u64, sink: &mut VecSink) {
        for i in 0..5 {
            let (rap, t) = if i == 0 {
                (RapClass::Idr, PictureType::I)
            } else {
                (RapClass::None, PictureType::P)
            };
            b.push(
                rau(first + i, Some(start + 3600 * i), meta(rap, true, t)),
                sink,
            );
        }
    }

    #[test]
    fn pts_discontinuity_opens_a_segment() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let a0 = 1_000_000;
        for g in 0..3 {
            ipppp(&mut b, g * 5, a0 + g * 18_000, &mut sink);
        }
        // RAP 0, 5, 10 vus : L = 5.
        assert_eq!(b.publish(false).unwrap().records.len(), 5);
        // Segment B : PTS plus petits de 10 s que ceux de A.
        let b0 = a0 - 900_000;
        ipppp(&mut b, 15, b0, &mut sink);
        // Le RAP qui ouvre B rend toute la fin de A publiable (L = 15).
        let tail = b.publish(false).unwrap();
        assert_eq!(tail.by_pres, (5..15).collect::<Vec<_>>());
        ipppp(&mut b, 20, b0 + 18_000, &mut sink);
        ipppp(&mut b, 25, b0 + 36_000, &mut sink);
        // La publication progressive continue dans B (préfixe par segment).
        let more = b.publish(false).unwrap();
        let pres: Vec<u32> = more.records.iter().map(|r| r.pres_idx).collect();
        assert_eq!(pres, (15..20).collect::<Vec<_>>());
        // R20 : PTS du flux gardé ; PTS de l'index une image après la fin de A.
        assert_eq!(more.records[0].pts_raw, b0 as i64);
        assert_eq!(
            more.records[0].pts,
            a0 as i64 + 2 * 18_000 + 4 * 3600 + 3600
        );
        let rest = b.publish(true).unwrap();
        assert_eq!(rest.by_pres, (20..30).collect::<Vec<_>>());
        let n = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-pts-discontinuity")
            .count();
        assert_eq!(n, 1);
        assert_eq!(sink.messages[0].decode_idx, Some(15));
    }

    #[test]
    fn segment_closes_unresolved_recovery() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let rec = RapClass::Recovery {
            frame_cnt: 50,
            broken_link: false,
        };
        b.push(
            rau(0, Some(10_000), meta(rec, true, PictureType::I)),
            &mut sink,
        );
        b.push(
            rau(1, Some(16_000), meta(RapClass::None, true, PictureType::P)),
            &mut sink,
        );
        b.push(
            rau(2, Some(13_000), meta(RapClass::None, false, PictureType::B)),
            &mut sink,
        );
        // Discontinuité signalée par le PCR : le RAP suivant ouvre un segment, même en avant.
        b.discontinuity = Some(0);
        b.push(
            rau(3, Some(900_000), meta(RapClass::Idr, true, PictureType::I)),
            &mut sink,
        );
        b.push(
            rau(
                4,
                Some(890_000),
                meta(RapClass::None, false, PictureType::B),
            ),
            &mut sink,
        );
        let first = b.publish(false).unwrap();
        assert_eq!(
            kinds(&first)[0],
            (
                0,
                RapKind::Recovery {
                    pres_span: 3,
                    broken_link: false,
                    exact: true
                },
                Leading::None
            )
        );
        assert_eq!(first.by_pres, [0, 2, 1]);
        let rest = b.publish(true).unwrap();
        assert_eq!(rest.by_pres, [4, 3]);
        assert!(b.discontinuity.is_none());
    }

    #[test]
    fn pts_segments_through_the_indexer() {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let pattern = [1, 2, 2, 1, 2, 2, 1, 2];
        for (i, t) in pattern.into_iter().enumerate() {
            ts.pes(PID, 1_000_000 + 3600 * i as u64, &au(t, 3), 184);
        }
        // 2e segment : 10 s plus tôt.
        for (i, t) in pattern.into_iter().enumerate() {
            ts.pes(PID, 100_000 + 3600 * i as u64, &au(t, 3), 184);
        }
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, PID);
        assert_eq!(e.len(), 16);
        assert!(e.iter().all(|(f, _)| f.pres_idx == f.decode_idx));
        assert_eq!(e[8].1.pts_raw, 100_000);
        assert_eq!(e[8].0.pts, 1_000_000 + 3600 * 8);
        let n = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-pts-discontinuity")
            .count();
        assert_eq!(n, 1);
        // Repère de l'index (consommé par l'alignement des pistes) : un segment par coupure,
        // ancré sur sa 1re image en présentation.
        let segs = idx.segments(PID);
        assert_eq!(
            segs,
            [
                Segment {
                    seg: 0,
                    first_decode_idx: 0,
                    start_offset: e[0].1.start.packet_offset,
                    anchor_raw33: 1_000_000,
                    anchor: 1_000_000,
                    lo: 1_000_000,
                    hi: 1_000_000 + 3600 * 7,
                    last_offset: e[7].1.end.packet_offset,
                },
                Segment {
                    seg: 1,
                    first_decode_idx: 8,
                    start_offset: e[8].1.start.packet_offset,
                    anchor_raw33: 100_000,
                    anchor: 1_000_000 + 3600 * 8,
                    lo: 1_000_000 + 3600 * 8,
                    hi: 1_000_000 + 3600 * 15,
                    last_offset: e[15].1.end.packet_offset,
                },
            ]
        );
        for (f, a) in &e {
            let s = segs[usize::from(f.decode_idx >= 8)];
            let raw33 = u64::try_from(a.pts_raw.rem_euclid(1 << 33)).unwrap();
            assert_eq!(s.anchor + wrap_diff(raw33, s.anchor_raw33), f.pts);
        }
        assert_eq!(idx.segments(0x1234), []);
        let seg_bytes = idx.with_video(PID, VideoIndex::segment_bytes).unwrap();
        assert!(seg_bytes >= 2 * size_of::<Segment>(), "{seg_bytes}");
    }

    /// Entrée dont chaque champ a sa valeur, abîmée et dépendante de l'image 7.
    fn base_record() -> Record {
        let mut params = ParamSet::EMPTY;
        params.insert(ParamSet::SPS);
        params.insert(ParamSet::GOP_HEADER);
        Record {
            start_packet: 0x0102_0304_0506_0708,
            end_packet: u64::MAX,
            pts: -5,
            pts_raw: i64::MIN,
            dts: i64::MAX,
            pes_packet: 188,
            packet_index: 7,
            size: u32::MAX,
            pres_idx: 3,
            pres_span: 9,
            packet_span: u32::MAX - 1,
            start_skip: 4,
            end_skip: u16::MAX,
            flags: FLAG_DTS | FLAG_DAMAGED | FLAG_STARTS_PES,
            params,
            nal_type: 19,
            fields: 2,
            picture: PictureType::B,
            rap: RapTag::None,
            leading: Leading::Decodable,
            stamps: StampFlags::DTS.with(StampFlags::FORBIDDEN),
            display_fields: 6,
            integrity: 1,
            lost_packets: 0,
            origins: ORIGIN_REFERENCE,
            detail: 8,
        }
    }

    #[test]
    fn record_keeps_a_lost_start() {
        let base = base_record();
        let lost = Integrity::StartLost(LostStart {
            why: LostWhy::PesStart,
            count: LostCount::About(300),
            packets: Some(15),
        });
        let (integrity, lost_packets, detail) = lost.to_parts();
        for (source, estimated) in [
            (StampSource::Read, false),
            (StampSource::Estimated, true),
            (StampSource::Unknown, false),
        ] {
            let r = Record {
                flags: FLAG_DAMAGED
                    | if source == StampSource::Read {
                        0
                    } else {
                        FLAG_ESTIMATED
                    },
                picture: PictureType::Unknown,
                integrity,
                lost_packets,
                origins: origins_of(source, estimated, false),
                detail,
                ..base
            };
            let mut row = Vec::new();
            r.to_bytes(&mut row);
            assert_eq!(Record::from_bytes(&row), Some(r));
            let (au, e) = (r.au(), r.entry(4));
            assert_eq!((au.integrity, au.pts_source), (lost, source));
            assert_eq!(au.dts, None);
            assert_eq!(au.dts_estimated, estimated.then_some(i64::MAX));
            assert_eq!((au.reference, au.depends_on), (false, None));
            assert!(au.damaged && e.start_lost);
            assert_eq!(e.picture, PictureType::Unknown);
        }
    }

    /// Type inconnu d'une image seulement abîmée (1er champ perdu, 2e champ P lu) : gardé.
    #[test]
    fn damaged_picture_of_unknown_type_roundtrips() {
        let r = Record {
            picture: PictureType::Unknown,
            fields: 2,
            ..base_record()
        };
        let mut row = Vec::new();
        r.to_bytes(&mut row);
        assert_eq!(Record::from_bytes(&row), Some(r));
        let (au, e) = (r.au(), r.entry(4));
        assert_eq!(au.integrity, Integrity::Damaged);
        assert_eq!((e.picture, e.start_lost), (PictureType::Unknown, false));
    }

    /// AU au début perdu n° `i`.
    fn lost_au(i: u64, pts: Option<u64>) -> ResolvedAu {
        ResolvedAu {
            loss: Some(i),
            start_lost: Some(LostWhy::SliceStart),
            lost_packets: Some(1),
            ..rau(i, pts, AuMeta::default())
        }
    }

    /// Entrées (champs, type, début perdu) d'une suite d'AU.
    fn paired(codec: Codec, aus: Vec<ResolvedAu>) -> Vec<(u8, PictureType, bool)> {
        let mut b = EntryBuilder::new(0x100, codec, 0, None);
        let mut sink = VecSink::default();
        for au in aus {
            b.push(au, &mut sink);
        }
        b.flush(&mut sink);
        b.pending
            .iter()
            .map(|e| (e.rec.fields, e.rec.picture, e.rec.entry(0).start_lost))
            .collect()
    }

    /// H.264 : deux champs de même `frame_num` dont le 1er est de référence sont une image, même si
    /// l'image perdue devant eux n'est qu'à un champ d'écart. Le point d'accès reste le leur.
    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn a_reference_pair_is_not_taken_by_the_lost_start_before_it() {
        let field = |i, pts, field, rap, picture| {
            rau(
                i,
                Some(pts),
                AuMeta {
                    field,
                    frame_num: Some(0),
                    ..meta(rap, true, picture)
                },
            )
        };
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        for au in [
            lost_au(0, Some(10_000)),
            field(1, 11_501, Field::Top, RapClass::Idr, PictureType::I),
            field(2, 13_003, Field::Bottom, RapClass::None, PictureType::P),
        ] {
            b.push(au, &mut sink);
        }
        b.flush(&mut sink);
        let got: Vec<_> = b
            .pending
            .iter()
            .map(|e| {
                (
                    e.rec.fields,
                    e.rec.picture,
                    e.rec.rap,
                    e.rec.entry(0).start_lost,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (1, PictureType::Unknown, RapTag::None, true),
                (2, PictureType::I, RapTag::Idr, false),
            ]
        );
    }

    /// Début de vidéo, structure encore inconnue : l'image perdue est un champ, ou une image entière,
    /// selon ce qui la suit.
    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn lost_start_before_the_first_pair() {
        use PictureType::{B, I, P, Unknown};
        let field = |i, pts, picture, field, num| {
            rau(
                i,
                pts,
                AuMeta {
                    field,
                    frame_num: num,
                    ..meta(RapClass::None, picture != B, picture)
                },
            )
        };
        let top = |i, t, picture, n| field(i, t, picture, Field::Top, Some(n));
        let bottom = |i, t, picture, n| field(i, t, picture, Field::Bottom, Some(n));
        let frame = |i, t| rau(i, Some(t), meta(RapClass::None, true, P));
        for codec in [Codec::H264, Codec::Mpeg2] {
            // Image entière perdue, puis des paires : elle est seule. Champs à 1501 ou 1502 (59,94 Hz).
            let got = paired(
                codec,
                vec![
                    lost_au(0, Some(10_000)),
                    top(1, Some(13_003), P, 1),
                    bottom(2, Some(14_504), P, 1),
                    top(3, Some(16_006), P, 2),
                    bottom(4, Some(17_507), P, 2),
                ],
            );
            assert_eq!(
                got,
                [(1, Unknown, true), (2, P, false), (2, P, false)],
                "{codec:?}"
            );
            // Champ perdu : B le dit, P non ; PTS sur les 1ers champs seulement, ou arrondis.
            for (kind, shown) in [(B, B), (I, I), (P, Unknown)] {
                for (second, next) in [(Some(11_502), Some(13_003)), (None, Some(13_003))] {
                    let got = paired(
                        codec,
                        vec![
                            lost_au(0, Some(10_000)),
                            bottom(1, second, kind, 1),
                            top(2, next, P, 2),
                            bottom(3, second.map(|_| 14_504), P, 2),
                        ],
                    );
                    assert_eq!(got, [(2, shown, false), (2, P, false)], "{codec:?}");
                }
            }
            // Champ perdu, un seul champ lu, fin du flux.
            let got = paired(
                codec,
                vec![lost_au(0, Some(10_000)), bottom(1, Some(11_501), B, 1)],
            );
            assert_eq!(got, [(2, B, false)], "{codec:?}");
            // Images entières : jamais appariées, même quand la durée d'image n'est pas connue.
            let mut aus: Vec<_> = (0..12)
                .map(|i| lost_au(i, Some(10_000 + 3600 * i)))
                .collect();
            aus.push(frame(12, 60_000));
            let got = paired(codec, aus);
            assert_eq!(got.len(), 13, "{codec:?}");
            assert_eq!(got.last(), Some(&(1, P, false)), "{codec:?}");
            // Flux qui passe des images entières aux champs sur une perte.
            let got = paired(
                codec,
                vec![
                    frame(0, 10_000),
                    frame(1, 13_600),
                    lost_au(2, Some(17_200)),
                    bottom(3, Some(19_000), P, 3),
                    top(4, Some(20_800), P, 4),
                    bottom(5, Some(22_600), P, 4),
                ],
            );
            assert_eq!(
                got,
                [
                    (1, P, false),
                    (1, P, false),
                    (2, Unknown, false),
                    (2, P, false)
                ],
                "{codec:?}"
            );
        }
    }

    /// Codes connus, mais que les drapeaux contredisent.
    #[test]
    fn record_rejects_contradictions() {
        let base = base_record();
        for (flags, integrity, origins) in [
            (base.flags, 0, base.origins),
            (FLAG_DTS, base.integrity, base.origins),
            (base.flags, base.integrity, 1),
            (base.flags | FLAG_ESTIMATED, base.integrity, 0),
            (base.flags, base.integrity, ORIGIN_DTS_ESTIMATED),
        ] {
            let bad = Record {
                flags,
                integrity,
                origins,
                ..base
            };
            let mut row = Vec::new();
            bad.to_bytes(&mut row);
            assert_eq!(Record::from_bytes(&row), None, "{bad:?}");
        }
    }

    #[test]
    fn record_bytes_roundtrip_and_reject_garbage() {
        let base = base_record();
        let raps = [
            RapTag::None,
            RapTag::Idr,
            RapTag::Cra,
            RapTag::Bla,
            RapTag::Recovery,
            RapTag::RecoveryBroken,
            RapTag::RecoveryApprox,
            RapTag::RecoveryApproxBroken,
            RapTag::Intra,
            RapTag::IntraClosed,
        ];
        let pictures = [
            PictureType::I,
            PictureType::P,
            PictureType::B,
            PictureType::Unknown,
        ];
        let leadings = [Leading::None, Leading::Skippable, Leading::Decodable];
        for (i, rap) in raps.into_iter().enumerate() {
            let r = Record {
                rap,
                picture: pictures[i % 4],
                leading: leadings[i % 3],
                ..base
            };
            let mut row = Vec::new();
            r.to_bytes(&mut row);
            assert_eq!(row.len(), RECORD_BYTES);
            assert_eq!(Record::from_bytes(&row), Some(r));
        }
        let au = base.au();
        assert!(!au.captions && au.damaged && !au.pts_estimated);
        assert_eq!((au.stamps, au.display_fields), (base.stamps, 6));
        assert_eq!(au.packet_span, u32::MAX - 1);
        assert_eq!(
            (au.integrity, au.pts_source, au.dts_estimated),
            (Integrity::Damaged, StampSource::Read, None)
        );
        assert_eq!(
            (au.reference, au.depends_on),
            (true, Some(DependsOn::Picture(7)))
        );
        assert!(!base.entry(0).start_lost);
        assert_eq!(
            (au.random_access, au.ends),
            (Some(false), AuEnds::default())
        );
        // Drapeaux d'unité : toutes les combinaisons, sans toucher aux autres.
        for bits in 0..16u8 {
            let on = |k: u8| bits >> k & 1 != 0;
            let ends = AuEnds {
                end_of_seq: on(0),
                end_of_stream: on(1),
            };
            for rai in [None, Some(on(2))] {
                let r = Record {
                    flags: FLAG_DTS | unit_flags(on(3), rai, ends),
                    integrity: 0,
                    detail: 0,
                    ..base
                };
                let mut row = Vec::new();
                r.to_bytes(&mut row);
                let au = Record::from_bytes(&row).unwrap().au();
                assert_eq!((au.captions, au.random_access, au.ends), (on(3), rai, ends));
                assert!(!au.damaged && !au.pts_estimated && au.dts.is_some());
            }
        }
        assert_eq!(au.dts, Some(i64::MAX));
        let mut row = Vec::new();
        base.to_bytes(&mut row);
        assert_eq!(Record::from_bytes(&row[..RECORD_BYTES - 1]), None);
        // Ligne d'un schéma antérieur (85 octets).
        assert_eq!(Record::from_bytes(&row[..85]), None);
        // Type, RAP, image de tête, intégrité, origines, paquets perdus : codes inconnus.
        for at in [80, 81, 82, 85, 86, 87] {
            let mut bad = row.clone();
            bad[at] = 0xEE;
            assert_eq!(Record::from_bytes(&bad), None, "octet {at}");
        }
        assert!(matches!(
            bad_row(3),
            StoreError::BadRowLength {
                len: 3,
                row_len: RECORD_BYTES
            }
        ));
    }

    #[test]
    fn index_errors_are_reissued_identically() {
        let os = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "refus");
        let cases = [
            IndexError::Cancelled,
            IndexError::Io(IoError::Truncated {
                expected_len: 10,
                actual_len: 4,
            }),
            IndexError::Io(IoError::Modified),
            IndexError::Io(IoError::InvalidData("x")),
            IndexError::Io(IoError::Os(os())),
            IndexError::Store(StoreError::Io(os())),
            IndexError::Store(StoreError::WriterStopped),
            IndexError::Store(StoreError::FrameIndexOverflow),
            IndexError::Store(StoreError::Discarded),
            IndexError::Store(StoreError::BadRowLength { len: 1, row_len: 2 }),
            IndexError::Store(StoreError::SearchUnavailable),
            IndexError::Store(StoreError::MissingFrameRow { track: 1, idx: 2 }),
            IndexError::Store(StoreError::UnsafeWorkDir(Box::new(Message::new(
                &PTS_DISCONTINUITY,
                Severity::Error,
                Family::Video,
                "x",
            )))),
        ];
        for e in &cases {
            let copy = reissue(e);
            assert_eq!(copy.to_string(), e.to_string());
            assert_eq!(
                std::mem::discriminant(&copy),
                std::mem::discriminant(e),
                "{e:?}"
            );
        }
        let IndexError::Io(IoError::Os(copy)) = reissue(&cases[4]) else {
            panic!("copie d'une erreur du système");
        };
        assert_eq!(copy.kind(), std::io::ErrorKind::PermissionDenied);
        // Erreur SQLite : rendue comme erreur d'entrée-sortie de même texte.
        let sqlite = IndexError::Store(StoreError::Sqlite(rusqlite::Error::QueryReturnedNoRows));
        let IndexError::Store(StoreError::Io(copy)) = reissue(&sqlite) else {
            panic!("copie d'une erreur SQLite");
        };
        assert_eq!(
            copy.to_string(),
            rusqlite::Error::QueryReturnedNoRows.to_string()
        );
        let failed = IndexError::Store(StoreError::WriterFailed(Arc::new(
            rusqlite::Error::QueryReturnedNoRows,
        )));
        assert_eq!(reissue(&failed).to_string(), failed.to_string());
    }

    #[test]
    fn pcr_discontinuity_resets_unwrap_and_segments_video() {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        for i in 0..4u64 {
            ts.pes(
                PID,
                3600 * (i + 1),
                &au(if i % 2 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        // Paquet d'adaptation seul sur le PID vidéo (PID de PCR) : discontinuité.
        let af = AfSpec {
            discontinuity: true,
            random_access: false,
            pcr: Some(Pcr { base: 50, ext: 0 }),
        };
        let cc = ts.next_cc(PID, 0);
        ts.packets.push(packet(PID, false, cc, Some(af), &[]));
        // Après la discontinuité, PTS en avant : seul l'indicateur ouvre le segment.
        for i in 0..4u64 {
            ts.pes(
                PID,
                500_000 + 3600 * i,
                &au(if i % 2 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(all(&idx, PID).len(), 8);
        assert_eq!(
            sink.messages
                .iter()
                .filter(|m| m.id == "ts-pts-discontinuity")
                .map(|m| m.decode_idx)
                .collect::<Vec<_>>(),
            [Some(4)]
        );
        let p = idx.store().pcrs(PID, 0, u64::MAX).unwrap();
        assert_eq!(
            p.last().map(|s| (s.pcr, s.discontinuity)),
            Some((15_000, true))
        );
    }

    /// Le `discontinuity_indicator` arrive alors qu'un RAP de l'ancienne base de temps est en
    /// cours (terminé par le paquet suivant) : ce RAP reste dans l'ancien segment, le segment
    /// s'ouvre au 1er RAP qui commence après le paquet de la discontinuité. PCR sur le PID
    /// vidéo, puis sur un PID propre.
    #[test]
    fn pcr_discontinuity_during_an_old_rap_opens_the_segment_at_the_next_one() {
        const PID: u16 = 0x100;
        for pcr_pid in [PID, 0x1FF] {
            let mut ts = Ts::default();
            ts.tables(0, pcr_pid, PID);
            // IDR, P, IDR : la dernière (un RAP de l'ancienne base) n'est terminée que par le
            // début du PES suivant, après la discontinuité.
            for (i, kind) in [1u64, 2, 1].into_iter().enumerate() {
                ts.pes(PID, 3600 * (i as u64 + 1), &au(kind, 3), 184);
            }
            let af = AfSpec {
                discontinuity: true,
                random_access: false,
                pcr: Some(Pcr { base: 50, ext: 0 }),
            };
            let cc = ts.next_cc(pcr_pid, 0);
            ts.packets.push(packet(pcr_pid, false, cc, Some(af), &[]));
            for (i, kind) in [1u64, 2, 1, 2].into_iter().enumerate() {
                ts.pes(PID, 500_000 + 3600 * i as u64, &au(kind, 3), 184);
            }
            let (idx, sink, r, _) = run(ts.bytes());
            r.unwrap();
            assert_eq!(all(&idx, PID).len(), 7, "PCR {pcr_pid:#x}");
            assert_eq!(
                sink.messages
                    .iter()
                    .filter(|m| m.id == "ts-pts-discontinuity")
                    .map(|m| m.decode_idx)
                    .collect::<Vec<_>>(),
                [Some(3)],
                "PCR {pcr_pid:#x}"
            );
        }
    }

    /// PTS des entrées en ordre de présentation.
    fn pts_by_pres(records: &[Record]) -> Vec<i64> {
        let mut r: Vec<&Record> = records.iter().collect();
        r.sort_by_key(|r| r.pres_idx);
        r.iter().map(|r| r.pts).collect()
    }

    #[test]
    fn published_pts_are_unique_and_increasing() {
        // R20 : un PTS réel répété et un PTS estimé qui retombe sur un PTS sorti des 256 récents.
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let n = 300;
        b.push(
            rau(0, Some(0), meta(RapClass::Idr, true, PictureType::I)),
            &mut sink,
        );
        for i in 1..n {
            b.push(
                rau(
                    i,
                    Some(3600 * i),
                    meta(RapClass::None, true, PictureType::P),
                ),
                &mut sink,
            );
        }
        // PTS de l'AU 1, puis une AU sans PTS estimée à 3600 + 3600 (PTS de l'AU 2).
        b.push(
            rau(n, Some(3600), meta(RapClass::None, true, PictureType::P)),
            &mut sink,
        );
        b.push(
            rau(n + 1, None, meta(RapClass::None, true, PictureType::P)),
            &mut sink,
        );
        let all = b.publish(true).unwrap();
        let pts = pts_by_pres(&all.records);
        assert!(
            pts.windows(2).all(|w| w[0] < w[1]),
            "PTS non strictement croissants en présentation"
        );
    }

    /// Ordre de décodage d'un GOP I P B B P B B… de `n` images (I P P… sans `b_frames`) :
    /// (type, rang de présentation).
    fn ibb(n: u64, b_frames: bool) -> Vec<(PictureType, u64)> {
        if !b_frames {
            let mut out = vec![(PictureType::I, 0)];
            out.extend((1..n).map(|r| (PictureType::P, r)));
            return out;
        }
        let mut out = vec![(PictureType::I, 0)];
        let mut p = 0;
        while p + 3 < n {
            out.push((PictureType::P, p + 3));
            out.extend([(PictureType::B, p + 1), (PictureType::B, p + 2)]);
            p += 3;
        }
        out
    }

    /// Deux segments I P B B (durée d'image 3600, 6 GOP de 10 images chacun), le 2e ouvert par
    /// une discontinuité du PCR et commencé par deux GOP sans B (les écarts de PTS en décodage y
    /// changent au fil du segment) ; `each` : publication après chaque AU, sinon à la fin seule.
    /// Rend (rang de présentation, PTS de l'index, PTS du flux) en ordre de décodage.
    fn two_segments(each: bool) -> Vec<(u32, i64, i64)> {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let mut records = Vec::new();
        let mut i = 0;
        for start in [1_000_000, 500_000] {
            b.discontinuity = (start == 500_000).then_some(0);
            for gop in 0..6 {
                for (pic, rank) in ibb(10, start == 1_000_000 || gop > 1) {
                    let rap = if pic == PictureType::I {
                        RapClass::Idr
                    } else {
                        RapClass::None
                    };
                    let pts = start + 3600 * (10 * gop + rank);
                    b.push(
                        rau(i, Some(pts), meta(rap, pic != PictureType::B, pic)),
                        &mut sink,
                    );
                    i += 1;
                    if each && let Some(batch) = b.publish(false) {
                        records.extend(batch.records);
                    }
                }
            }
        }
        b.flush(&mut sink);
        records.extend(b.publish(true).map(|x| x.records).unwrap_or_default());
        records
            .iter()
            .map(|r| (r.pres_idx, r.pts, r.pts_raw))
            .collect()
    }

    #[test]
    fn segment_pts_do_not_depend_on_publication_cadence() {
        // R20 : le décalage d'un segment ouvert par une discontinuité ne dépend que du flux, pas
        // de l'instant où ses images sont publiées.
        let each = two_segments(true);
        let at_end = two_segments(false);
        assert_eq!(each.len(), 120);
        assert_eq!(each, at_end);
    }

    #[test]
    fn segment_starts_one_frame_duration_after_the_previous() {
        // Durée d'image : écart des PTS en présentation (3600), pas en décodage (3600 et 14400
        // en alternance avec des images B).
        let e = two_segments(false);
        let first = e.iter().find(|r| r.2 == 500_000).unwrap();
        assert_eq!(first.1, 1_000_000 + 3600 * 60);
    }

    /// `gops` GOP de 10 images I P B B (durée d'image 3600) sur `pid` à partir de `start`, les
    /// `plain` premiers sans B.
    fn push_gops(ts: &mut Ts, pid: u16, start: u64, gops: u64, plain: u64) {
        for gop in 0..gops {
            for (pic, rank) in ibb(10, gop >= plain) {
                let pct = match pic {
                    PictureType::I => 1,
                    PictureType::P => 2,
                    PictureType::B => 3,
                    PictureType::Unknown => unreachable!("flux synthétique entier"),
                };
                ts.pes(pid, start + 3600 * (10 * gop + rank), &au(pct, 3), 184);
            }
        }
    }

    /// Cadences d'indexation comparées : (publication, taille des lectures). `ZERO` publie à
    /// chaque bloc, `MAX` à la fin seule.
    const CADENCES: [(Duration, usize); 4] = [
        (Duration::ZERO, 16 << 10),
        (Duration::MAX, 16 << 10),
        (Duration::ZERO, 64 << 10),
        (Duration::MAX, 4 << 20),
    ];

    /// Index de `pid` (rang de présentation, PTS de l'index, PTS du flux) à la cadence `cadence`.
    fn pts_with(data: &[u8], pid: u16, cadence: (Duration, usize)) -> Vec<(u32, i64, i64)> {
        let src = MemSource::new(data.to_vec());
        let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
        let opts = IndexOptions {
            chunk_size: cadence.1,
            publish_every: cadence.0,
            ..IndexOptions::default()
        };
        let mut sink = VecSink::default();
        index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false)).unwrap();
        all(&out, pid)
            .iter()
            .map(|(f, a)| (f.pres_idx, f.pts, a.pts_raw))
            .collect()
    }

    #[test]
    fn segment_pts_through_the_indexer_do_not_depend_on_publication_cadence() {
        // Même fichier (2e segment commencé par six GOP sans B), à chaque cadence de `CADENCES`
        // (publication à chaque bloc ou à la fin seule, blocs de 16 Kio à 4 Mio).
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        push_gops(&mut ts, PID, 1_000_000, 12, 0);
        let af = AfSpec {
            discontinuity: true,
            random_access: false,
            pcr: Some(Pcr { base: 50, ext: 0 }),
        };
        let cc = ts.next_cc(PID, 0);
        ts.packets.push(packet(PID, false, cc, Some(af), &[]));
        push_gops(&mut ts, PID, 500_000, 12, 6);
        let data = ts.bytes();
        let each_block = pts_with(&data, PID, CADENCES[0]);
        assert_eq!(each_block.len(), 240);
        for c in &CADENCES[1..] {
            assert_eq!(each_block, pts_with(&data, PID, *c), "{c:?}");
        }
        let first = each_block.iter().find(|r| r.2 == 500_000).unwrap();
        assert_eq!(first.1, 1_000_000 + 3600 * 120);
    }

    #[test]
    fn returning_pid_pts_do_not_depend_on_publication_cadence() {
        // Un PID qui revient reprend une durée d'image après son dernier PTS, durée lue avant
        // son départ.
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        push_gops(&mut ts, 0x100, 1_000_000, 12, 0);
        ts.tables(1, 0x101, 0x101);
        push_gops(&mut ts, 0x101, 90_000, 1, 0);
        ts.tables(2, 0x100, 0x100);
        push_gops(&mut ts, 0x100, 500_000, 12, 6);
        let data = ts.bytes();
        let each_block = pts_with(&data, 0x100, CADENCES[0]);
        assert_eq!(each_block.len(), 240);
        for c in &CADENCES[1..] {
            assert_eq!(each_block, pts_with(&data, 0x100, *c), "{c:?}");
        }
        let first = each_block.iter().find(|r| r.2 == 500_000).unwrap();
        assert_eq!(first.1, 1_000_000 + 3600 * 120);
    }

    // ------------------------------------------------------------ PTS d'index, correctif 2

    /// AU résolue n° `i` avec son DTS.
    fn rau_dts(i: u64, pts: Option<u64>, dts: Option<u64>, meta: AuMeta) -> ResolvedAu {
        ResolvedAu {
            dts,
            ..rau(i, pts, meta)
        }
    }

    #[test]
    fn estimated_pts_follow_presentation_order_with_b_frames() {
        // GOP fermés I P B B… (durée d'image 3600) aux DTS conformes (une image d'avance sur le
        // 1er PTS) ; une I, une P et une B sans PTS (GOP 2), puis une P et une B (GOP 3).
        const D: u64 = 3600;
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let mut truth = Vec::new();
        let mut idx = 0u64;
        for gop in 0..4u64 {
            for (pic, rank) in ibb(10, true) {
                let pts = 1_000_000 + D * (10 * gop + rank);
                let dts = 1_000_000 + D * idx - D;
                let missing = matches!(idx, 20..=22 | 34 | 35);
                let rap = if pic == PictureType::I {
                    RapClass::Idr
                } else {
                    RapClass::None
                };
                let m = meta(rap, pic != PictureType::B, pic);
                let ts = if missing {
                    (None, None)
                } else {
                    (Some(pts), Some(dts))
                };
                b.push(rau_dts(idx, ts.0, ts.1, m), &mut sink);
                truth.push(pts as i64);
                idx += 1;
            }
        }
        let all = b.publish(true).unwrap();
        let got: Vec<i64> = all.records.iter().map(|r| r.pts_raw).collect();
        assert_eq!(got, truth);
        assert_eq!(
            sink.messages
                .iter()
                .filter(|m| m.id == "ts-au-no-pts")
                .count(),
            5
        );
    }

    #[test]
    fn short_segment_keeps_the_known_frame_duration() {
        // 50 images/s (1800) : un segment d'une seule image entre deux discontinuités ne fait
        // pas retomber la durée d'image à 3600.
        const D: u64 = 1800;
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let mut i = 0;
        for (start, n) in [(1_000_000, 10), (5_000_000, 1), (9_000_000, 10)] {
            b.discontinuity = (start != 1_000_000).then_some(0);
            for k in 0..n {
                let (rap, t) = if k == 0 {
                    (RapClass::Idr, PictureType::I)
                } else {
                    (RapClass::None, PictureType::P)
                };
                b.push(rau(i, Some(start + D * k), meta(rap, true, t)), &mut sink);
                i += 1;
            }
        }
        let all = b.publish(true).unwrap();
        let pts: Vec<i64> = all.records.iter().map(|r| r.pts).collect();
        let d = D as i64;
        assert_eq!(pts[10], pts[9] + d, "segment d'une image");
        assert_eq!(pts[11], pts[10] + d, "segment suivant");
    }

    #[test]
    fn frame_duration_never_falls_below_a_frame_without_dts() {
        // Flux réordonné sans DTS (non conforme) et P sans PTS : I (0), P (3, sans PTS), B (1).
        // L'écart I → B en décodage (une image sur deux AU) n'est pas une durée d'image : le
        // segment suivant commence une durée d'image (3600) après, pas une demi.
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let (i, p, bp) = (PictureType::I, PictureType::P, PictureType::B);
        b.push(
            rau(0, Some(1_000_000), meta(RapClass::Idr, true, i)),
            &mut sink,
        );
        b.push(rau(1, None, meta(RapClass::None, true, p)), &mut sink);
        b.push(
            rau(2, Some(1_003_600), meta(RapClass::None, false, bp)),
            &mut sink,
        );
        b.discontinuity = Some(0);
        b.push(
            rau(3, Some(5_000_000), meta(RapClass::Idr, true, i)),
            &mut sink,
        );
        b.push(
            rau(4, Some(5_003_600), meta(RapClass::None, true, p)),
            &mut sink,
        );
        let all = b.publish(true).unwrap();
        let last_a = all.records[..3].iter().map(|r| r.pts).max().unwrap();
        assert_eq!(all.records[3].pts - last_a, 3600);
    }

    #[test]
    fn au_without_pts_at_a_segment_head_is_anchored_on_its_first_real_pts() {
        // Discontinuité, puis un RAP et une P sans PTS en tête du nouveau segment, dont le
        // repère recule de 5 s. Au 1er PTS réel du segment, la tête y est recalée : une image
        // avant lui en ordre de décodage (flux sans B : PTS = DTS), 1re en présentation, et le
        // PTS d'index du segment suit le segment précédent sans trou.
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        ipppp(&mut b, 0, 1_000_000, &mut sink);
        b.discontinuity = Some(0);
        b.push(
            rau(5, None, meta(RapClass::Idr, true, PictureType::I)),
            &mut sink,
        );
        b.push(
            rau(6, None, meta(RapClass::None, true, PictureType::P)),
            &mut sink,
        );
        b.push(
            rau(7, Some(507_200), meta(RapClass::None, true, PictureType::P)),
            &mut sink,
        );
        ipppp(&mut b, 8, 510_800, &mut sink);
        let all = b.publish(true).unwrap();
        let r = &all.records;
        let raw: Vec<i64> = r[5..8].iter().map(|r| r.pts_raw).collect();
        assert_eq!(raw, [500_000, 503_600, 507_200]);
        assert_eq!(r[5].pres_idx, 5, "1re image du segment en présentation");
        let pts: Vec<i64> = r.iter().map(|r| r.pts).collect();
        assert!(
            pts.windows(2).all(|w| w[1] - w[0] == 3600),
            "PTS d'index sans trou : {pts:?}"
        );
        let segments = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-pts-discontinuity")
            .count();
        assert_eq!(segments, 1);
    }

    /// Discontinuité après un segment I P P P P (entrées 0 à 4, depuis 1 000 000), puis la tête
    /// `head` du nouveau segment, sans PTS (entrées 5…), dont le repère recule à 500 000 ; puis
    /// une P au 1er PTS réel du segment (une image après la tête) et un segment I P P P P. Rend
    /// les entrées publiées et le nombre de `ts-pts-discontinuity`.
    fn head_then_real(head: &[(RapClass, PictureType)]) -> (Vec<Record>, usize) {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        ipppp(&mut b, 0, 1_000_000, &mut sink);
        b.discontinuity = Some(0);
        let mut n = 5;
        for &(rap, t) in head {
            b.push(rau(n, None, meta(rap, true, t)), &mut sink);
            n += 1;
        }
        let real = 500_000 + 3600 * (n - 5);
        b.push(
            rau(n, Some(real), meta(RapClass::None, true, PictureType::P)),
            &mut sink,
        );
        ipppp(&mut b, n + 1, real + 3600, &mut sink);
        let all = b.publish(true).unwrap();
        let segments = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-pts-discontinuity")
            .count();
        (all.records, segments)
    }

    /// La tête du 2e segment de [`head_then_real`] (`len` entrées) est recalée sur le 1er PTS
    /// réel : PTS du flux depuis 500 000 de 3600 en 3600, rangs de présentation et PTS d'index
    /// sans trou.
    fn assert_reanchored(r: &[Record], len: usize) {
        let raw: Vec<i64> = r[5..=5 + len].iter().map(|r| r.pts_raw).collect();
        let want: Vec<i64> = (0..=len as i64).map(|k| 500_000 + 3600 * k).collect();
        assert_eq!(raw, want, "tête recalée sur le 1er PTS réel");
        let pres: Vec<u32> = r.iter().map(|r| r.pres_idx).collect();
        let decode: Vec<u32> = (0..r.len() as u32).collect();
        assert_eq!(pres, decode, "flux sans B : présentation = décodage");
        let pts: Vec<i64> = r.iter().map(|r| r.pts).collect();
        assert!(
            pts.windows(2).all(|w| w[1] - w[0] == 3600),
            "PTS d'index sans trou : {pts:?}"
        );
    }

    #[test]
    fn segment_head_with_two_raps_is_reanchored_as_a_whole() {
        // Revue finale de M4 (tests manquants) : deux points de reprise sans PTS dans la tête,
        // sous le seuil de trois qui décide une coupe : toute la tête est recalée d'un même
        // décalage, le 2d RAP compris.
        let (i, p) = (PictureType::I, PictureType::P);
        let head = [
            (RapClass::Idr, i),
            (RapClass::None, p),
            (RapClass::Idr, i),
            (RapClass::None, p),
        ];
        let (r, segments) = head_then_real(&head);
        assert_eq!(segments, 1);
        assert_eq!(r.len(), 15);
        assert_reanchored(&r, head.len());
        let raps: Vec<usize> = (0..r.len()).filter(|&k| r[k].rap == RapTag::Idr).collect();
        assert_eq!(raps, [0, 5, 7, 10]);
    }

    #[test]
    fn segment_head_with_a_non_idr_rap_is_reanchored() {
        // Revue finale de M4 (tests manquants) : tête ouverte par un point de reprise non IDR
        // (H.264, image I précédée d'un SEI « recovery point »), sans PTS.
        let head = [
            (
                RapClass::Recovery {
                    frame_cnt: 0,
                    broken_link: false,
                },
                PictureType::I,
            ),
            (RapClass::None, PictureType::P),
        ];
        let (r, segments) = head_then_real(&head);
        assert_eq!(segments, 1);
        assert_eq!(r.len(), 13);
        assert_reanchored(&r, head.len());
        assert_eq!(r[5].rap, RapTag::Recovery, "point de reprise non IDR gardé");
    }

    /// Deux segments I B B P B B (durée 3600, I et P à 3 images d'avance sur leur DTS : B de tête
    /// après l'I), le 2e ouvert par une discontinuité ; `head_pts` : l'I du 2e a son PTS.
    /// Rend le genre de tête des entrées du 2e segment, et son PTS du flux.
    fn leading_after_discontinuity(head_pts: bool) -> (Vec<Leading>, Vec<i64>) {
        const D: u64 = 3600;
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        // (rang de présentation, rang de décodage, type) : I3 B1 B2 P6 B4 B5.
        let gop = [
            (3, 0, PictureType::I),
            (1, 1, PictureType::B),
            (2, 2, PictureType::B),
            (6, 3, PictureType::P),
            (4, 4, PictureType::B),
            (5, 5, PictureType::B),
        ];
        let mut n = 0;
        for start in [1_000_000, 500_000] {
            b.discontinuity = (start == 500_000).then_some(0);
            for (pres, dec, t) in gop {
                let (pts, dts) = (start + D * pres, start + D * dec);
                let rap = if t == PictureType::I {
                    RapClass::Idr
                } else {
                    RapClass::None
                };
                let known = head_pts || start == 1_000_000 || t != PictureType::I;
                let ts = if known {
                    (Some(pts), Some(dts))
                } else {
                    (None, None)
                };
                let m = meta(rap, t != PictureType::B, t);
                b.push(rau_dts(n, ts.0, ts.1, m), &mut sink);
                n += 1;
            }
        }
        let all = b.publish(true).unwrap();
        let r = &all.records[6..];
        (
            r.iter().map(|r| r.leading).collect(),
            r.iter().map(|r| r.pts_raw).collect(),
        )
    }

    #[test]
    fn reanchored_head_rap_classifies_leading_pictures_like_a_real_one() {
        // Le RAP de tête sans PTS, recalé, classe ses B de tête comme s'il avait son PTS.
        let (real, real_pts) = leading_after_discontinuity(true);
        let (estimated, estimated_pts) = leading_after_discontinuity(false);
        assert_eq!(real[1..3], [Leading::Decodable, Leading::Decodable]);
        assert_eq!(estimated_pts, real_pts);
        assert_eq!(estimated, real);
    }

    #[test]
    fn segment_head_with_a_decided_cut_keeps_its_estimates() {
        // Tête sans PTS de trois RAP : une coupe est décidée dans la tête avant le 1er PTS
        // réel. La tête garde ses PTS estimés depuis 0 (pas de recalage d'entrées décidées) ;
        // l'index reste unique et croissant (R20).
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        ipppp(&mut b, 0, 1_000_000, &mut sink);
        b.discontinuity = Some(0);
        let (i, p) = (PictureType::I, PictureType::P);
        for (n, rap) in [(5, true), (6, false), (7, true), (8, false), (9, true)] {
            let (class, t) = if rap {
                (RapClass::Idr, i)
            } else {
                (RapClass::None, p)
            };
            b.push(rau(n, None, meta(class, true, t)), &mut sink);
        }
        assert_eq!(b.decided(), 7, "coupe décidée dans la tête");
        b.push(
            rau(10, Some(520_000), meta(RapClass::None, true, p)),
            &mut sink,
        );
        let all = b.publish(true).unwrap();
        let raw: Vec<i64> = all.records[5..10].iter().map(|r| r.pts_raw).collect();
        assert_eq!(raw, [0, 3600, 7200, 10_800, 14_400]);
        let mut by_pres: Vec<(u32, i64)> =
            all.records.iter().map(|r| (r.pres_idx, r.pts)).collect();
        by_pres.sort_unstable();
        assert!(by_pres.windows(2).all(|w| w[0].1 < w[1].1), "{by_pres:?}");
    }

    #[test]
    fn segment_head_without_pts_does_not_depend_on_publication_cadence() {
        // Même cas dans un TS (discontinuité du PCR, I et P sans PTS en tête) : index identique
        // à toutes les cadences, sans trou entre les segments.
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        push_gops(&mut ts, PID, 1_000_000, 3, 3);
        let af = AfSpec {
            discontinuity: true,
            random_access: false,
            pcr: Some(Pcr { base: 50, ext: 0 }),
        };
        let cc = ts.next_cc(PID, 0);
        ts.packets.push(packet(PID, false, cc, Some(af), &[]));
        for pct in [1, 2] {
            let cc = ts.next_cc(PID, 0);
            let p = pes_packets(PID, cc, &pes_bytes(None, None, &au(pct, 3)), 184);
            ts.next_cc(PID, p.len());
            ts.packets.extend(p);
        }
        for k in 2..30u64 {
            ts.pes(PID, 500_000 + 3600 * k, &au(2, 3), 184);
        }
        ts.pes(PID, 500_000 + 3600 * 30, &au(1, 3), 184);
        let data = ts.bytes();
        let first = pts_with(&data, PID, CADENCES[0]);
        assert_eq!(first.len(), 61);
        let index: Vec<i64> = first.iter().map(|r| r.1).collect();
        assert!(
            index.windows(2).all(|w| w[1] - w[0] == 3600),
            "PTS d'index sans trou : {index:?}"
        );
        assert_eq!(first[30].2, 500_000);
        for c in &CADENCES[1..] {
            assert_eq!(first, pts_with(&data, PID, *c), "{c:?}");
        }
    }

    #[test]
    fn estimated_pts_in_a_b_pyramid_with_open_gops_stay_close() {
        // Pyramide de B (P, B de référence, b, b : M = 4) et GOP ouverts (I suivie de B de tête),
        // DTS conformes : une AU sur trois sans PTS. Les PTS d'index restent uniques et
        // croissants avec le rang de présentation ; un PTS estimé reste à moins de M images du
        // vrai (limite écrite dans la doc du module).
        const D: i64 = 3600;
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        // (rang de présentation, RAP, référence, type) d'une mini-GOP après son ancre.
        let mini = [(4, true, PictureType::P), (2, true, PictureType::B)];
        let leaves = [(1, PictureType::B), (3, PictureType::B)];
        let mut truth = Vec::new();
        let mut idx = 0u64;
        let mut push = |b: &mut EntryBuilder, rank: i64, rap: RapClass, r: bool, t: PictureType| {
            let pts = 1_000_000 + D * rank;
            let dts = 1_000_000 + D * (idx as i64 - 2);
            let ts = if idx % 3 == 2 {
                (None, None)
            } else {
                (Some(pts.cast_unsigned()), Some(dts.cast_unsigned()))
            };
            b.push(rau_dts(idx, ts.0, ts.1, meta(rap, r, t)), &mut sink);
            truth.push(pts);
            idx += 1;
        };
        push(&mut b, 0, RapClass::Idr, true, PictureType::I);
        for gop in 0..6i64 {
            let open = RapClass::Intra {
                closed_gop: false,
                broken_link: false,
            };
            for m in 0..3i64 {
                let anchor = 12 * gop + 4 * m;
                if m == 2 && gop < 5 {
                    // I de GOP ouvert : présentée après ses B de tête.
                    push(&mut b, anchor + 4, open, true, PictureType::I);
                } else {
                    let (r, _, t) = mini[0];
                    push(&mut b, anchor + r, RapClass::None, true, t);
                }
                let (r, _, t) = mini[1];
                push(&mut b, anchor + r, RapClass::None, true, t);
                for (r, t) in leaves {
                    push(&mut b, anchor + r, RapClass::None, false, t);
                }
            }
        }
        let all = b.publish(true).unwrap();
        let mut by_pres: Vec<(u32, i64)> =
            all.records.iter().map(|r| (r.pres_idx, r.pts)).collect();
        by_pres.sort_unstable();
        assert!(
            by_pres.windows(2).all(|w| w[0].1 < w[1].1),
            "PTS d'index non croissants"
        );
        for (r, t) in all.records.iter().zip(&truth) {
            let err = (r.pts_raw - t).abs();
            assert!(
                err < 4 * D,
                "AU {} : {} au lieu de {t}",
                r.packet_index,
                r.pts_raw
            );
        }
    }

    /// MPEG-2 sans bourrage (un paquet par AU) : I (1) précédée des en-têtes, ou P (2).
    fn small_au(pct: u64) -> Vec<u8> {
        let mut v = Vec::new();
        if pct == 1 {
            v.extend(unit(&SH));
            v.extend(unit(&SEQ_EXT));
            v.extend(unit(&gop()));
        }
        v.extend(unit(&picture(pct)));
        v.extend(unit(&pce(3)));
        v.extend(unit(&SLICE));
        v
    }

    #[test]
    fn forced_publication_does_not_depend_on_publication_cadence() {
        // Entrée hostile : seule la coupe [0, 2) passe la règle du préfixe (l'AU 3, PTS
        // 100 000, dépasse toutes les suivantes) ; l'attente atteint le plafond. Publication à
        // chaque bloc ou à la fin seule, blocs de 16 Kio à 4 Mio : mêmes entrées, mêmes messages.
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        for (pts, pct) in [(0, 1), (10, 2), (20, 1), (100_000, 2)] {
            ts.pes(PID, pts, &small_au(pct), 184);
        }
        for n in 4..3 * MAX_PENDING as u64 {
            let pct = if n % 5 == 0 { 1 } else { 2 };
            ts.pes(PID, 20_000 + n, &small_au(pct), 184);
        }
        let data = ts.bytes();
        let run_with = |(publish_every, chunk_size): (Duration, usize)| {
            let src = MemSource::new(data.clone());
            let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
            let opts = IndexOptions {
                chunk_size,
                publish_every,
                ..IndexOptions::default()
            };
            let mut sink = VecSink::default();
            index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false)).unwrap();
            let entries: Vec<(u32, i64, i64)> = all(&out, PID)
                .iter()
                .map(|(f, a)| (f.pres_idx, f.pts, a.pts_raw))
                .collect();
            let msgs: Vec<String> = sink
                .messages
                .iter()
                .filter(|m| m.sub_family == SUB_FAMILY)
                .map(|m| format!("{} {:?} {:?}", m.id, m.decode_idx, m.params))
                .collect();
            (entries, msgs)
        };
        let (each_entries, each_msgs) = run_with(CADENCES[0]);
        assert_eq!(each_entries.len(), 3 * MAX_PENDING);
        assert!(
            each_msgs
                .iter()
                .any(|m| m.starts_with("ts-index-forced-publish")),
            "{each_msgs:?}"
        );
        for c in &CADENCES[1..] {
            let (entries, msgs) = run_with(*c);
            assert_eq!(each_msgs, msgs, "{c:?}");
            assert!(each_entries == entries, "entrées différentes : {c:?}");
        }
    }

    #[test]
    fn segments_get_unique_pts() {
        // R20 : après une discontinuité (PCR), le flux reprend les mêmes PTS ; l'index les
        // décale au-delà du segment précédent et garde le PTS du flux à part.
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let stream_pts = |i: u64| 3600 * (i % 4 + 1);
        for i in 0..4u64 {
            ts.pes(
                PID,
                stream_pts(i),
                &au(if i % 2 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        let af = AfSpec {
            discontinuity: true,
            random_access: false,
            pcr: Some(Pcr { base: 50, ext: 0 }),
        };
        let cc = ts.next_cc(PID, 0);
        ts.packets.push(packet(PID, false, cc, Some(af), &[]));
        for i in 4..8u64 {
            ts.pes(
                PID,
                stream_pts(i),
                &au(if i % 2 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, PID);
        assert_eq!(e.len(), 8);
        let mut by_pres: Vec<(u32, i64)> = e.iter().map(|(f, _)| (f.pres_idx, f.pts)).collect();
        by_pres.sort_unstable();
        assert!(
            by_pres.windows(2).all(|w| w[0].1 < w[1].1),
            "PTS non uniques ou non croissants : {by_pres:?}"
        );
        let raw: Vec<i64> = e.iter().map(|(_, a)| a.pts_raw).collect();
        let expected: Vec<i64> = (0..8u64).map(|i| stream_pts(i) as i64).collect();
        assert_eq!(raw, expected, "PTS du flux");
        assert!(e.iter().all(|(f, a)| f.pts == a.pts));
    }

    /// Paquets bruts → piste (comme l'indexeur, coupe forcée comprise) ; rend les lots forcés.
    fn feed_track(t: &mut Track, packets: &[[u8; 188]], sink: &mut VecSink) -> Vec<Batch> {
        let mut forced = Vec::new();
        for (i, raw) in packets.iter().enumerate() {
            let sp = ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet: crate::packet::parse_packet(raw).unwrap(),
            };
            t.push(&sp, sink);
            forced.extend(t.builder.forced(sink));
            let [chunks, pes, gaps, pending, unresolved] = t.sizes();
            assert!(chunks <= MAX_CHUNKS && pes <= MAX_CHUNKS + 1 && gaps <= MAX_GAPS);
            assert!(pending < MAX_PENDING && unresolved <= pending);
        }
        forced
    }

    #[test]
    fn check_after_index_fails_the_join() {
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        ts.pes(0x100, 3600, &au(1, 3), 184);
        let data = ts.bytes();
        let len = data.len() as u64;
        let spawn = |after: AfterIndex| {
            let out = Arc::new(TsIndex::for_test(PacketFormat::Ts188, len));
            let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(data.clone()));
            let h = spawn_index_then(
                src,
                0,
                Arc::clone(&out),
                IndexOptions::default(),
                OwnedSink::Plain(Box::new(VecSink::default())),
                after,
                Vec::new(),
            );
            let r = h.join();
            let n = out.with_video(0x100, VideoIndex::published);
            // Passe terminée dans les deux cas, réussie ou non.
            assert!(out.pass_ended());
            (r, out.progress().complete, n)
        };
        let (r, complete, n) = spawn(Box::new(|| Err(IoError::Modified)));
        assert!(matches!(r, Err(IndexError::Io(IoError::Modified))), "{r:?}");
        // Entrées publiées, mais jamais `complete` : `open_progressive` ne rend pas Ok sur
        // la foi d'un index complet dont le contrôle de fin a échoué.
        assert!(!complete, "index vu complet malgré l'échec du contrôle");
        assert_eq!(n, Some(1));
        let (r, complete, n) = spawn(Box::new(|| Ok(())));
        assert!(r.is_ok() && complete && n == Some(1));
    }

    /// TS qui finit par une AU faite seulement de jeux de paramètres (en-tête de séquence,
    /// extension, GOP, sans image ni tranche) : ni entrée finale, ni `ts-au-unresolved`.
    #[test]
    fn trailing_parameter_sets_give_no_entry() {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        ts.pes(PID, 3600, &au(1, 3), 184);
        ts.pes(PID, 7200, &au(2, 3), 184);
        let mut params = unit(&SH);
        params.extend(unit(&SEQ_EXT));
        params.extend(unit(&gop()));
        ts.pes(PID, 10800, &params, 184);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(all(&idx, PID).len(), 2);
        let ids: Vec<&str> = sink.messages.iter().map(|m| m.id).collect();
        assert!(!ids.contains(&"ts-au-unresolved"), "{ids:?}");
    }

    /// `pass_ended` : faux avant la passe, vrai après une passe annulée (index jamais complet) ou
    /// une passe synchrone allée au bout ; `pass_cancelled` : vrai après l'annulation seulement.
    #[test]
    fn pass_ended_follows_every_outcome() {
        let mut ts = Ts::default();
        ts.tables(0, 0x100, 0x100);
        ts.pes(0x100, 3600, &au(1, 3), 184);
        let data = ts.bytes();
        let len = data.len() as u64;
        let out = TsIndex::for_test(PacketFormat::Ts188, len);
        assert!(!out.pass_ended());
        assert!(!out.wait_pass_end(Duration::from_millis(1)));
        let cancelled = AtomicBool::new(true);
        let r = index(
            &MemSource::new(data.clone()),
            0,
            &out,
            &IndexOptions::default(),
            &mut VecSink::default(),
            &cancelled,
        );
        assert!(matches!(r, Err(IndexError::Cancelled)), "{r:?}");
        assert!(out.pass_ended() && !out.progress().complete);
        assert!(out.wait_pass_end(Duration::ZERO));
        assert!(out.pass_cancelled());
        // Fin de passe notifiée à une attente en cours (sans sondage) : réveillée bien avant
        // son échéance.
        let out = Arc::new(TsIndex::for_test(PacketFormat::Ts188, len));
        let waiter = {
            let out = Arc::clone(&out);
            std::thread::spawn(move || {
                let t0 = std::time::Instant::now();
                (out.wait_pass_end(Duration::from_secs(60)), t0.elapsed())
            })
        };
        index(
            &MemSource::new(data),
            0,
            &out,
            &IndexOptions::default(),
            &mut VecSink::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let (ended, elapsed) = waiter.join().unwrap();
        assert!(ended && elapsed < Duration::from_secs(30), "{elapsed:?}");
        assert!(out.pass_ended() && out.progress().complete);
        assert!(!out.pass_cancelled());
    }

    #[test]
    fn unresolved_au_is_reported() {
        let mut t = Track::new(0x100, Codec::Mpeg2, 0, None, SyntaxLevel::Full);
        let mut sink = VecSink::default();
        let meta = AuMeta::default();
        // Frontière vide, puis octets jamais vus (aucun chunk).
        let empty = AuBoundary {
            start: 5,
            end: 5,
            meta,
            start_read: true,
            read_at: 0,
        };
        assert!(t.resolve(&empty, None, &mut sink).is_none());
        let unseen = AuBoundary {
            start: 0,
            end: 100,
            meta,
            start_read: true,
            read_at: 0,
        };
        assert!(t.resolve(&unseen, None, &mut sink).is_none());
        // Octets connus, PES oublié.
        let packets = pes_packets(0x100, 0, &pes_bytes(Some(0), None, &au(1, 3)), 184);
        feed_track(&mut t, &packets, &mut sink);
        t.pes.clear();
        let known = AuBoundary {
            start: 0,
            end: 10,
            meta,
            start_read: true,
            read_at: 0,
        };
        assert!(t.resolve(&known, None, &mut sink).is_none());
        let n = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-au-unresolved")
            .count();
        assert_eq!(n, 3);
        assert!(sink.messages.iter().all(|m| m.id != "ts-au-too-large"));
    }

    #[test]
    fn empty_pes_and_gaps_are_bounded() {
        let mut t = Track::new(0x100, Codec::Mpeg2, 0, None, SyntaxLevel::Full);
        let mut sink = VecSink::default();
        // 10 000 PES sans octet d'ES, compteur qui saute de 2 à chaque paquet (un trou chacun) : chacun
        // annonce une image perdue, gardée dans la limite de `MAX_GAPS` ; plus le PES en cours.
        let packets: Vec<[u8; 188]> = (0..10_000u64)
            .flat_map(|i| pes_packets(0x100, (2 * i) as u8, &pes_bytes(Some(i), None, &[]), 184))
            .collect();
        feed_track(&mut t, &packets, &mut sink);
        let [chunks, pes, gaps, _, _] = t.sizes();
        assert_eq!((chunks, pes, gaps), (0, MAX_GAPS + 1, 1));
        assert!(sink.messages.iter().filter(|m| m.id == "ts-cc-gap").count() > 9000);
    }

    /// Un octet d'ES par PES, dans une seule longue unité, un trou devant chacun : la fin de l'unité ne
    /// rend pas une image par PES.
    #[test]
    fn hidden_pictures_are_bounded() {
        let mut t = Track::new(0x100, Codec::Mpeg2, 0, None, SyntaxLevel::Full);
        let mut sink = VecSink::default();
        let one = |i: u64, es: &[u8]| {
            pes_packets(0x100, (2 * i) as u8, &pes_bytes(Some(i), None, es), 184)
        };
        let n = 3 * MAX_GAPS as u64;
        let mut packets = one(0, &au(1, 3));
        packets.extend((1..n).flat_map(|i| one(i, &[0x55])));
        feed_track(&mut t, &packets, &mut sink);
        let hiding = t.pes.iter().filter(|p| p.hides_a_picture()).count();
        assert_eq!((hiding, t.hiding), (MAX_GAPS, MAX_GAPS));
        assert!(t.builder.added() <= 1);
        // L'image suivante finit l'unité : tout ce qui était caché sort d'un coup. Les PES dont la
        // place n'a pas été gardée manquent aux DTS : la porte les compte, dans sa propre limite.
        for raw in one(n, &au(2, 3)).iter().chain(&one(n + 1, &au(2, 3))) {
            let sp = ScannedPacket {
                offset: n * 188,
                index: n,
                packet: crate::packet::parse_packet(raw).unwrap(),
            };
            t.push(&sp, &mut sink);
        }
        t.gate.flush(false, &mut t.passed);
        t.deliver(&mut sink);
        let added = t.builder.added() as usize;
        assert!((MAX_GAPS..=n as usize + 2).contains(&added), "{added}");
        assert!(t.gate.added() as usize <= added - MAX_GAPS);
        assert_eq!(t.hiding, 0);
    }

    #[test]
    fn stream_without_rap_is_force_published() {
        const PID: u16 = 0x100;
        const N: u64 = 5000;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let mut frame = au(2, 3);
        frame.truncate(40);
        for i in 0..N {
            ts.pes(PID, 3600 * (i + 1), &frame, 184);
        }
        // Piste seule : attente bornée ; lots forcés triés par PTS (ici l'ordre de décodage).
        let mut track = Track::new(PID, Codec::Mpeg2, 0, None, SyntaxLevel::Full);
        let mut sink = VecSink::default();
        let forced = feed_track(&mut track, &ts.packets, &mut sink);
        assert!(!forced.is_empty());
        assert!(forced.iter().all(|b| {
            b.records
                .iter()
                .enumerate()
                .all(|(i, r)| b.by_pres[i] == r.pres_idx)
        }));
        // Indexeur complet : toutes les images, `pres_idx` = rang de décodage (PTS croissants
        // en décodage), message.
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, PID);
        assert_eq!(e.len() as u64, N);
        assert!(e.iter().all(|(f, _)| f.pres_idx == f.decode_idx));
        let m = sink
            .messages
            .iter()
            .find(|m| m.id == "ts-index-forced-publish")
            .unwrap();
        assert_eq!(
            m.params[1],
            ("count", ma_core::Param::UInt(MAX_PENDING as u64))
        );
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn recovery_beyond_cap_is_unresolved() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let rec = RapClass::Recovery {
            frame_cnt: 300,
            broken_link: true,
        };
        b.push(rau(0, Some(0), meta(rec, true, PictureType::I)), &mut sink);
        let n = u64::from(ma_es::MAX_RECOVERY_FRAMES) + 1;
        for i in 1..=n {
            b.push(
                rau(i, Some(i * 10), meta(RapClass::None, true, PictureType::P)),
                &mut sink,
            );
        }
        ipppp(&mut b, n + 1, 1_000_000, &mut sink);
        ipppp(&mut b, n + 6, 1_100_000, &mut sink);
        let out = b.publish(false).unwrap();
        assert_eq!(
            out.records[0].rap_kind(),
            RapKind::Recovery {
                pres_span: u32::MAX,
                broken_link: true,
                exact: true
            }
        );
    }

    #[test]
    fn huge_recovery_frame_cnt_is_bounded() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let rec = RapClass::Recovery {
            frame_cnt: 65_535,
            broken_link: false,
        };
        b.push(rau(0, Some(0), meta(rec, true, PictureType::I)), &mut sink);
        let n = u64::from(ma_es::MAX_RECOVERY_FRAMES) + 1;
        for i in 1..=n {
            b.push(
                rau(i, Some(i * 10), meta(RapClass::None, true, PictureType::P)),
                &mut sink,
            );
        }
        // Borné à 256 : R = AU 256, [0, 256) compte 256 AU de référence (RAP compris) ; mais la
        // fenêtre plafonnée est non résolue (`u32::MAX`).
        assert_eq!(b.unresolved, Vec::<u32>::new());
        assert_eq!(b.pending[0].recovery.unwrap().r, Some(256));
        ipppp(&mut b, n + 1, 1_000_000, &mut sink);
        ipppp(&mut b, n + 6, 1_100_000, &mut sink);
        let out = b.publish(false).unwrap();
        assert_eq!(
            out.records[0].rap_kind(),
            RapKind::Recovery {
                pres_span: u32::MAX,
                broken_link: false,
                exact: true
            }
        );
    }

    // ------------------------------------------------------------ correction 2

    #[test]
    fn forced_tries_the_normal_cut_first() {
        // Flux sain (GOP de 5) jamais publié périodiquement : au plafond, préfixe normal, sans
        // message, rangs de présentation par PTS.
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let mut published = 0;
        for g in 0..(MAX_PENDING as u64 / 5 + 2) {
            ipppp(&mut b, g * 5, g * 18_000, &mut sink);
            if let Some(batch) = b.forced(&mut sink) {
                assert!(batch.records.first().is_some_and(|r| r.rap != RapTag::None));
                published += batch.records.len();
            }
            assert!(b.pending.len() <= MAX_PENDING);
        }
        assert!(published >= MAX_PENDING - 10, "{published}");
        assert!(
            sink.messages
                .iter()
                .all(|m| m.id != "ts-index-forced-publish")
        );
    }

    /// Lot forcé IBBP (R23) : IDR, puis des groupes P B B (ordre de décodage) sans autre RAP,
    /// jusqu'au plafond ; rend le lot publié.
    fn forced_ibbp() -> Batch {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        b.push(
            rau(0, Some(0), meta(RapClass::Idr, true, PictureType::I)),
            &mut sink,
        );
        let mut i = 1;
        for g in 0..(MAX_PENDING as u64 - 1) / 3 {
            let base = 3 * g * 3600;
            for (pts, t, r) in [
                (base + 3 * 3600, PictureType::P, true),
                (base + 3600, PictureType::B, false),
                (base + 2 * 3600, PictureType::B, false),
            ] {
                b.push(rau(i, Some(pts), meta(RapClass::None, r, t)), &mut sink);
                i += 1;
            }
        }
        b.flush(&mut sink);
        let batch = b.forced(&mut sink).expect("lot forcé");
        assert!(
            sink.messages
                .iter()
                .any(|m| m.id == "ts-index-forced-publish")
        );
        batch
    }

    #[test]
    fn forced_batch_gets_index_pts_in_stream_order() {
        // R23 : même forcé, le lot reçoit ses rangs et ses PTS d'index dans l'ordre des PTS du
        // flux, l'ordre où un vrai décodeur sort les images.
        let batch = forced_ibbp();
        assert_eq!(batch.records.len(), MAX_PENDING);
        let mut r: Vec<&Record> = batch.records.iter().collect();
        r.sort_by_key(|r| r.pres_idx);
        assert!(r.windows(2).all(|w| w[0].pts_raw < w[1].pts_raw));
        assert!(r.windows(2).all(|w| w[0].pts < w[1].pts));
    }

    #[test]
    fn forced_batch_is_navigable_by_a_poc_order_decoder() {
        // R23 : décodeur qui sort par POC (ordre des PTS du flux), et non par PTS de l'index.
        // Toute image d'un lot forcé IBBP est servie, P comprises.
        use ma_decode::fake::{FakeFactory, FakeSource, oracle};
        use ma_decode::{ModePref, NavConfig, Navigator, Size, Viewport};
        let batch = forced_ibbp();
        let entries: Vec<FrameEntry> = (0u32..)
            .zip(&batch.records)
            .map(|(d, r)| r.entry(d))
            .collect();
        let src = FakeSource::from_entries(Codec::H264, entries.clone());
        let factory = FakeFactory {
            output_key: Some(batch.records.iter().map(|r| r.pts_raw).collect()),
            ..FakeFactory::new(&src)
        };
        let mut nav = Navigator::new(
            Arc::new(src),
            Arc::new(factory),
            ModePref::SoftwareOnly,
            NavConfig::default(),
        )
        .unwrap();
        let vp = Viewport::fit(ma_decode::fake::FAKE_SIZE, Size { w: 32, h: 18 });
        // Les 4 premiers groupes : P (décodage 1, 4, 7, 10) et leurs B.
        for e in &entries[..13] {
            let frame = nav
                .frame(e.pres_idx, vp, None, &|| false)
                .unwrap_or_else(|err| panic!("image {} ({:?}) : {err}", e.pres_idx, e.picture));
            assert_eq!(oracle(&frame.image), Some(e.pres_idx), "{:?}", e.picture);
        }
    }

    #[test]
    fn pending_pcrs_are_bounded() {
        const PCR_PID: u16 = 0x1FF0;
        let mut ts = Ts::default();
        ts.tables(0, PCR_PID, 0x100);
        let n = 2 * MAX_PCR_PENDING + 10;
        for i in 0..n {
            let af = AfSpec {
                discontinuity: false,
                random_access: false,
                pcr: Some(Pcr {
                    base: i as u64,
                    ext: 0,
                }),
            };
            ts.packets.push(packet(PCR_PID, false, 0, Some(af), &[]));
        }
        let out = TsIndex::for_test(PacketFormat::Ts188, 0);
        let mut ix = Indexer::new(&out, SyntaxLevel::Full, &Discontinuities::empty());
        let mut sink = VecSink::default();
        for (i, raw) in ts.packets.iter().enumerate() {
            let sp = ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet: crate::packet::parse_packet(raw).unwrap(),
            };
            ix.packet(&sp, &mut sink).unwrap();
            assert!(ix.pcr.values().all(|t| t.buf.len() < MAX_PCR_PENDING));
        }
        // Déjà versés sans publication : 2 lots de 4096 ; le reste à la publication.
        out.store().flush().unwrap();
        assert_eq!(
            out.store().pcrs(PCR_PID, 0, u64::MAX).unwrap().len(),
            2 * MAX_PCR_PENDING
        );
        ix.publish(true, 0).unwrap();
        out.store().flush().unwrap();
        let p = out.store().pcrs(PCR_PID, 0, u64::MAX).unwrap();
        assert_eq!(p.len(), n);
        assert!(p.windows(2).all(|w| w[0].pcr < w[1].pcr));
    }

    // ------------------------------------------------------------ correction 3

    /// Flux tout intra (chaque AU est un RAP) dont la tête (AU 1, PTS 100 000) dépasse toutes
    /// les suivantes : la règle du préfixe n'est jamais satisfaite.
    fn hostile_intra(b: &mut EntryBuilder, n: u64, sink: &mut VecSink) -> Vec<Batch> {
        let i = PictureType::I;
        b.push(rau(0, Some(0), meta(RapClass::Idr, true, i)), sink);
        b.push(rau(1, Some(100_000), meta(RapClass::Idr, true, i)), sink);
        let mut out = Vec::new();
        for k in 2..n {
            b.push(rau(k, Some(20_000 + k), meta(RapClass::Idr, true, i)), sink);
            out.extend(b.forced(sink));
        }
        out
    }

    #[test]
    fn prefix_rule_work_is_linear_on_a_hostile_intra_stream() {
        // R16 : chaque entrée en attente n'est examinée qu'un nombre borné de fois, même quand
        // chaque AU est un RAP et qu'aucune coupe ne passe (sinon O(MAX_PENDING) par AU).
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let n = 3 * MAX_PENDING as u64;
        let batches = hostile_intra(&mut b, n, &mut sink);
        assert!(!batches.is_empty());
        assert!(
            b.scan_work <= 8 * n,
            "{} entrées examinées pour {n} AU",
            b.scan_work
        );
    }

    #[test]
    fn incremental_cut_matches_the_full_scan_around_forced_cuts() {
        // Chaque coupe décidée égale celle du calcul complet, y compris après les coupes forcées
        // (examen repris à zéro).
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        b.check_cuts = true;
        let mut sink = VecSink::default();
        let (i, p) = (PictureType::I, PictureType::P);
        for (n, &(pts, rap)) in [(0, true), (10, false), (20, true), (100_000, false)]
            .iter()
            .enumerate()
        {
            let r = if rap { RapClass::Idr } else { RapClass::None };
            b.push(
                rau(n as u64, Some(pts), meta(r, true, if rap { i } else { p })),
                &mut sink,
            );
        }
        for n in 4..3 * MAX_PENDING as u64 {
            let rap = if n % 5 == 0 {
                RapClass::Idr
            } else {
                RapClass::None
            };
            // Hostile jusqu'à la 1re coupe forcée, puis sain (PTS au-delà de tout).
            let pts = if n < 6000 {
                20_000 + n
            } else {
                200_000 + 10 * n
            };
            b.push(rau(n, Some(pts), meta(rap, true, p)), &mut sink);
            b.forced(&mut sink);
        }
        assert!(b.publish(true).is_some());
        assert!(
            sink.messages
                .iter()
                .any(|m| m.id == "ts-index-forced-publish")
        );
    }

    /// Une AU d'un flux tiré au hasard : (genre de RAP, référence, saut de PTS, discontinuité).
    fn arb_au() -> impl Strategy<Value = (u8, bool, i64, bool)> {
        (
            0u8..10,
            any::<bool>(),
            -5i64..20,
            proptest::bool::weighted(0.03),
        )
    }

    proptest! {
        #[test]
        fn incremental_cut_matches_the_full_scan(
            aus in proptest::collection::vec(arb_au(), 1..400)
        ) {
            // RAP, points de reprise (résolus ou non), PTS qui reculent, discontinuités et
            // publications au fil de l'eau : chaque coupe décidée égale le calcul complet.
            let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
            b.check_cuts = true;
            let mut sink = VecSink::default();
            let mut pts = 1_000_000i64;
            let mut out = 0;
            for (n, &(rap, reference, jump, disc)) in aus.iter().enumerate() {
                let class = match rap {
                    0 | 1 => RapClass::Idr,
                    2 => RapClass::Recovery { frame_cnt: u32::from(rap) + n as u32 % 4, broken_link: false },
                    _ => RapClass::None,
                };
                if disc {
                    b.discontinuity.get_or_insert(0);
                }
                pts += 3600 * jump;
                let t = if reference { PictureType::P } else { PictureType::B };
                let raw = pts.rem_euclid(1 << 33) as u64;
                b.push(rau(n as u64, Some(raw), meta(class, reference, t)), &mut sink);
                if n % 7 == 0 {
                    out += b.publish(false).map_or(0, |x| x.records.len());
                }
            }
            b.flush(&mut sink);
            out += b.publish(true).map_or(0, |x| x.records.len());
            prop_assert_eq!(out, aus.len());
        }
    }

    #[test]
    fn tiny_decided_cut_does_not_hide_the_ceiling() {
        let mut b = EntryBuilder::new(0x100, Codec::H264, 0, None);
        let mut sink = VecSink::default();
        let (i, p) = (PictureType::I, PictureType::P);
        // Seul le RAP n° 2 passe la règle du préfixe : l'AU 3 (PTS 100 000) dépasse toutes les
        // suivantes (PTS 20 000 et plus, moins d'1 s en dessous : pas de nouveau segment).
        let head = [
            (0, RapClass::Idr, i),
            (10, RapClass::None, p),
            (20, RapClass::Idr, i),
            (100_000, RapClass::None, p),
        ];
        for (n, &(pts, rap, t)) in head.iter().enumerate() {
            b.push(rau(n as u64, Some(pts), meta(rap, true, t)), &mut sink);
        }
        let total = 3 * MAX_PENDING as u64;
        let (mut silent, mut forced) = (0, 0);
        for n in 4..total {
            let rap = if n % 5 == 0 {
                RapClass::Idr
            } else {
                RapClass::None
            };
            b.push(rau(n, Some(20_000 + n), meta(rap, true, p)), &mut sink);
            if n == 5 {
                // La coupe [0, 2) est décidée à l'ajout du RAP suivant, puis plus aucune.
                assert_eq!(b.decided(), 2);
            }
            let before = sink.messages.len();
            if let Some(batch) = b.forced(&mut sink) {
                if sink.messages.len() > before {
                    if forced == 0 {
                        // Un seul appel ramène l'attente sous le seuil bas.
                        assert!(b.pending.len() < MAX_PENDING / 2, "{}", b.pending.len());
                    }
                    forced += 1;
                } else {
                    // Attente totale au plafond : la petite coupe décidée part sans message.
                    assert_eq!(batch.records.len(), 2);
                    silent += 1;
                }
            }
            assert!(b.pending.len() <= MAX_PENDING);
        }
        // Une coupe forcée par remplissage du plafond (non décidé), pas une par AU.
        assert_eq!(silent, 1);
        assert!((1..=3).contains(&forced), "{forced}");
        let messages = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-index-forced-publish")
            .count();
        assert_eq!(messages, forced);
    }

    #[test]
    fn stored_detail_missing_from_the_base_is_an_error() {
        let idx = TsIndex::for_test(PacketFormat::Ts188, 0);
        {
            let mut sh = idx.write();
            let mut v = VideoIndex::new(0x100, Codec::Mpeg2, false);
            let e = FrameEntry {
                decode_idx: 0,
                pres_idx: 0,
                pts: 0,
                picture: PictureType::I,
                rap: RapKind::Idr,
                leading: Leading::None,
                start_lost: false,
            };
            // Donnée pour validée (`committed = 1`) sans jamais avoir été envoyée.
            v.frames.push(&[e], &[0], &[0; RECORD_BYTES], 1).unwrap();
            sh.videos.push(v);
        }
        let r = idx.au(0x100, 0);
        assert!(
            matches!(
                r,
                Err(StoreError::MissingFrameRow {
                    track: 0x100,
                    idx: 0
                })
            ),
            "{r:?}"
        );
        assert_eq!(idx.au(0x100, 1).unwrap(), None);
    }

    /// STRUCT.TREE.06 : `open` choisit la vidéo sur l'index complet. La PMT du programme 2 et
    /// ~16 Mio de ses images précèdent celle du programme 1 : une source fixée à la 1re
    /// publication prendrait le programme 2.
    #[test]
    fn open_selects_the_first_program_once_fully_indexed() {
        let mut ts = Ts::default();
        ts.psi(0, &pat(1, 0, &[(1, PMT_PID), (2, PMT_PID + 1)]));
        ts.psi(PMT_PID + 1, &pmt(2, 0, 0x200, &[], &[(0x02, 0x200, &[])]));
        for i in 0..45_000u64 {
            ts.pes(
                0x200,
                3600 * (i + 1),
                &au(if i % 12 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        ts.psi(0, &pat(1, 0, &[(1, PMT_PID), (2, PMT_PID + 1)]));
        ts.psi(PMT_PID, &pmt(1, 0, 0x100, &[], &[(0x02, 0x100, &[])]));
        for i in 0..24u64 {
            ts.pes(
                0x100,
                3600 * (i + 1),
                &au(if i % 12 == 0 { 1 } else { 2 }, 3),
                184,
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pmt2_first.ts");
        std::fs::write(&path, ts.bytes()).unwrap();
        drop(ts);
        let src = crate::TsAuSource::open(&path).unwrap();
        assert_eq!(src.pid(), 0x100);
        assert!(src.index().progress().complete);
    }

    /// Un programme dont la PMT déclare deux vidéos MPEG-2, 0x200 puis 0x100 ; `with_200` : 0x200
    /// a des images (après celles de 0x100 dans le fichier), sinon elle n'en a aucune.
    fn two_videos_200_first(with_200: bool) -> Vec<u8> {
        let mut ts = Ts::default();
        ts.psi(0, &pat(1, 0, &[(1, PMT_PID)]));
        ts.psi(
            PMT_PID,
            &pmt(1, 0, 0x100, &[], &[(0x02, 0x200, &[]), (0x02, 0x100, &[])]),
        );
        let pids: &[u16] = if with_200 { &[0x100, 0x200] } else { &[0x100] };
        for &pid in pids {
            for i in 0..24u64 {
                ts.pes(
                    pid,
                    3600 * (i + 1),
                    &au(if i % 12 == 0 { 1 } else { 2 }, 3),
                    184,
                );
            }
        }
        ts.bytes()
    }

    /// STRUCT.TREE.06 : la 1re vidéo dans l'ordre de la PMT, pas le plus petit PID ni la 1re
    /// publiée (les images de 0x100 précèdent celles de 0x200 dans le fichier).
    #[test]
    fn open_follows_the_pmt_order_not_the_pid_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pmt_200_first.ts");
        std::fs::write(&path, two_videos_200_first(true)).unwrap();
        let src = crate::TsAuSource::open(&path).unwrap();
        assert_eq!(src.pid(), 0x200);
        let (src, handle) = crate::TsAuSource::open_progressive(&path).unwrap();
        assert_eq!(src.pid(), 0x200);
        drop(handle);
    }

    /// `open_progressive` (`TsFile::wait_first_frame`) : la 1re vidéo de la PMT n'a aucune image ;
    /// à la fin de l'indexation, la 1re qui en a est choisie.
    #[test]
    fn progressive_open_skips_a_first_video_without_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pmt_200_empty.ts");
        std::fs::write(&path, two_videos_200_first(false)).unwrap();
        let (src, handle) = crate::TsAuSource::open_progressive(&path).unwrap();
        assert_eq!(src.pid(), 0x100);
        assert!(src.index().progress().complete);
        assert_eq!(src.index().videos().first().map(|v| v.0), Some(0x200));
        drop(handle);
        assert_eq!(crate::TsAuSource::open(&path).unwrap().pid(), 0x100);
    }

    // ------------------------------------------------------------ syntaxe vidéo (M4)

    /// Flux H.264 synthétiques (Main, 80 × 45 macroblocs, POC de type 0, CAVLC).
    mod avc {
        use ma_bits::{BitWriter, escape};

        pub const PID: u16 = 0x100;

        fn nal(header: u8, w: BitWriter) -> Vec<u8> {
            let mut v = vec![header];
            v.extend(escape(&w.finish()));
            v
        }

        /// SPS 0 ; `reserved` : valeur de `reserved_zero_2bits` (octet 2 de l'unité).
        pub fn sps(reserved: u8) -> Vec<u8> {
            let mut w = BitWriter::new();
            w.u(8, 77);
            w.u(8, 0);
            w.u(8, 40);
            w.ue(0); // seq_parameter_set_id
            w.ue(0); // log2_max_frame_num_minus4
            w.ue(0); // pic_order_cnt_type
            w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
            w.ue(1); // max_num_ref_frames
            w.u(1, 0);
            w.ue(79);
            w.ue(44);
            w.u(1, 1); // frame_mbs_only_flag
            w.u(1, 1);
            w.u(1, 0);
            w.u(1, 0);
            let mut v = nal(0x67, w);
            v[2] |= reserved & 3;
            v
        }

        /// PPS `id` (SPS 0), lu jusqu'à `rbsp_trailing_bits`.
        pub fn pps(id: u32) -> Vec<u8> {
            let mut w = BitWriter::new();
            w.ue(id);
            w.ue(0);
            w.u(1, 0);
            w.u(1, 0);
            w.ue(0);
            w.ue(0);
            w.ue(0);
            w.u(1, 0);
            w.u(2, 0);
            w.se(0);
            w.se(0);
            w.se(0);
            w.u(1, 1); // deblocking_filter_control_present_flag
            w.u(1, 0);
            w.u(1, 0);
            nal(0x68, w)
        }

        /// PPS 0 de `pic_init_qp_minus26` = `qp` (deux contenus distincts du même jeu).
        pub fn pps_qp(id: u32, qp: u32) -> Vec<u8> {
            let mut w = BitWriter::new();
            w.ue(id);
            w.ue(0);
            w.u(1, 0);
            w.u(1, 0);
            w.ue(0);
            w.ue(0);
            w.ue(0);
            w.u(1, 0);
            w.u(2, 0);
            w.se(i32::try_from(qp).unwrap());
            w.se(0);
            w.se(0);
            w.u(1, 1);
            w.u(1, 0);
            w.u(1, 0);
            nal(0x68, w)
        }

        /// En-tête de tranche conforme (sans données), image `frame` : IDR de type I, sinon P
        /// de référence ; `first_mb`, `pps` : champs écrits tels quels.
        pub fn slice_bits(idr: bool, first_mb: u32, pps: u32, frame: u64) -> Vec<u8> {
            let mut w = BitWriter::new();
            w.ue(first_mb);
            w.ue(if idr { 7 } else { 5 });
            w.ue(pps);
            w.u(4, if idr { 0 } else { frame % 16 });
            if idr {
                w.ue(0); // idr_pic_id
            }
            w.u(6, (2 * frame) % 64); // pic_order_cnt_lsb
            if !idr {
                w.u(1, 0); // num_ref_idx_active_override_flag
                w.u(1, 0); // ref_pic_list_modification_flag_l0
            }
            if idr {
                w.u(1, 0); // no_output_of_prior_pics_flag
                w.u(1, 0); // long_term_reference_flag
            } else {
                w.u(1, 0); // adaptive_ref_pic_marking_mode_flag
            }
            w.se(0); // slice_qp_delta
            w.ue(1); // disable_deblocking_filter_idc
            w.u(16, 0xA5A5);
            let mut v = vec![if idr { 0x65 } else { 0x41 }];
            v.extend(escape(&w.finish()));
            v
        }

        pub fn slice(idr: bool, first_mb: u32, frame: u64) -> Vec<u8> {
            slice_bits(idr, first_mb, 0, frame)
        }

        /// Unités précédées d'un code de début de 4 octets.
        pub fn es(units: &[Vec<u8>]) -> Vec<u8> {
            let mut v = Vec::new();
            for u in units {
                v.extend_from_slice(&[0, 0, 0, 1]);
                v.extend_from_slice(u);
            }
            v
        }

        pub fn aud() -> Vec<u8> {
            vec![0x09, 0xF0]
        }

        /// NAL de bourrage (type 12) de `n` octets 0xFF.
        pub fn filler(n: usize) -> Vec<u8> {
            let mut v = vec![0x0C];
            v.resize(1 + n, 0xFF);
            v.push(0x80);
            v
        }

        /// Image P (AUD et une tranche conforme).
        pub fn p(frame: u64) -> Vec<u8> {
            es(&[aud(), slice(false, 0, frame)])
        }
    }

    impl Ts {
        /// PAT et PMT : une vidéo H.264 `avc::PID`, PID de PCR.
        fn avc_tables(&mut self) {
            self.psi(0, &pat(1, 0, &[(1, PMT_PID)]));
            self.psi(PMT_PID, &pmt(1, 0, avc::PID, &[], &[(0x1B, avc::PID, &[])]));
        }
    }

    fn syntax_of(sink: &VecSink) -> Vec<&Message> {
        sink.messages
            .iter()
            .filter(|m| m.family == Family::Syntax)
            .collect()
    }

    fn value_of(m: &Message) -> Option<i64> {
        m.params.iter().find_map(|(k, v)| match (*k, v) {
            ("value", Param::Int(v)) => Some(*v),
            _ => None,
        })
    }

    /// Image 0 : AUD, bourrage, SPS (`reserved_zero_2bits` = `reserved`), PPS, IDR ; puis 5
    /// images P. Le SPS commence au 3e paquet vidéo (offset d'ES 360 de son en-tête).
    fn sps_in_third_packet(reserved: u8) -> Ts {
        let mut ts = Ts::default();
        ts.avc_tables();
        let es0 = avc::es(&[
            avc::aud(),
            avc::filler(344),
            avc::sps(reserved),
            avc::pps(0),
            avc::slice(true, 0, 0),
        ]);
        assert_eq!(es0[360], 0x67);
        ts.pes(avc::PID, 3600, &es0, 184);
        for i in 1..6 {
            ts.pes(avc::PID, 3600 * (i + 1), &avc::p(i), 184);
        }
        ts
    }

    #[test]
    fn syntax_fault_is_positioned_in_a_ts() {
        let (idx, sink, r, _) = run(sps_in_third_packet(3).bytes());
        r.unwrap();
        assert_eq!(all(&idx, avc::PID).len(), 6);
        let syn = syntax_of(&sink);
        assert_eq!(syn.len(), 1, "{syn:?}");
        let m = syn[0];
        assert_eq!(m.id, "syn-h264-sps-reserved-zero");
        assert_eq!((m.family, m.sub_family), (Family::Syntax, "h264"));
        assert_eq!((m.pid, m.decode_idx), (Some(avc::PID), Some(0)));
        // PAT, PMT, puis les paquets vidéo : le 3e est le 5e du fichier.
        assert_eq!((m.offset, m.packet), (Some(4 * 188), Some(4)));
        assert_eq!((value_of(m), m.cause), (Some(3), None));
        // Le flux conforme ne donne aucun message de syntaxe.
        let (_, sink, r, _) = run(sps_in_third_packet(0).bytes());
        r.unwrap();
        assert!(syntax_of(&sink).is_empty(), "{:?}", syntax_of(&sink));
    }

    /// Images 0 à 6 ; l'image 2 (intacte) a une 2e tranche fautive (`first_mb_in_slice` =
    /// 5000) ; l'image 4 a deux tranches conformes, la 2e commence au 3e paquet de son PES
    /// (`00 00 00 01 41` finit le 2e) et le 4e paquet commence par des octets qui, lus comme
    /// un en-tête, donnent `first_mb_in_slice` = 5000. Rend le flux et le rang du 3e paquet
    /// de l'image 4 dans le fichier.
    fn two_slices_image_4() -> (Ts, usize) {
        let mut ts = Ts::default();
        ts.avc_tables();
        let es0 = avc::es(&[avc::aud(), avc::sps(0), avc::pps(0), avc::slice(true, 0, 0)]);
        ts.pes(avc::PID, 3600, &es0, 184);
        let mut at = 0;
        for i in 1..7u64 {
            let es = match i {
                2 => avc::es(&[
                    avc::aud(),
                    avc::slice(false, 0, i),
                    avc::slice(false, 5000, i),
                ]),
                4 => {
                    // PES : 14 octets d'en-tête ; l'octet `41` de la 2e tranche est le dernier
                    // du 2e paquet (octet de PES 367, d'ES 353).
                    let mut es = avc::es(&[avc::aud(), avc::slice(false, 0, i)]);
                    es.resize(349, 0xA5);
                    es.extend([0, 0, 0, 1]);
                    es.extend(avc::slice_bits(false, 1800, 0, i));
                    assert_eq!(es[353], 0x41);
                    // Fin du 3e paquet (octet de PES 551, d'ES 537).
                    es.resize(538, 0xA5);
                    es.extend([0x00, 0x09, 0xC4, 0xFF]);
                    es.resize(700, 0xA5);
                    at = ts.packets.len() + 2;
                    es
                }
                _ => avc::p(i),
            };
            ts.pes(avc::PID, 3600 * (i + 1), &es, 184);
        }
        (ts, at)
    }

    #[test]
    fn syntax_fault_in_a_damaged_image_cites_the_loss() {
        let (mut ts, lost) = two_slices_image_4();
        // Intact : une seule faute (image 2), sans cause.
        let (_, sink, r, _) = run(ts.bytes());
        r.unwrap();
        let syn = syntax_of(&sink);
        assert_eq!(syn.len(), 1, "{syn:?}");
        assert_eq!((syn[0].decode_idx, syn[0].cause), (Some(2), None));
        // Paquet retiré : celui qui le suit prend son rang.
        ts.packets.remove(lost);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        let entries = all(&idx, avc::PID);
        assert_eq!(entries.len(), 7);
        assert!(entries[4].1.damaged);
        assert_eq!(entries.iter().filter(|(_, a)| a.damaged).count(), 1);
        assert!(sink.messages.iter().any(|m| m.id == "ts-cc-gap"));
        let syn = syntax_of(&sink);
        let first_mb: Vec<&&Message> = syn
            .iter()
            .filter(|m| m.id == "syn-h264-slice-first-mb")
            .collect();
        assert_eq!(first_mb.len(), 2, "{syn:?}");
        assert_eq!((first_mb[0].decode_idx, first_mb[0].cause), (Some(2), None));
        assert_eq!(first_mb[1].decode_idx, Some(4));
        assert_eq!(first_mb[1].cause, Some(Cause::loss(lost as u64)));
        assert_eq!(value_of(first_mb[1]), Some(5000));
        // Toutes les fautes de l'image 4 citent la perte.
        for m in syn.iter().filter(|m| m.decode_idx == Some(4)) {
            assert_eq!(m.cause, Some(Cause::loss(lost as u64)), "{m:?}");
        }
    }

    #[test]
    fn events_of_a_skipped_au_go_to_the_next_entry() {
        let mut ts = Ts::default();
        ts.avc_tables();
        let es0 = avc::es(&[avc::aud(), avc::sps(0), avc::pps(0), avc::slice(true, 0, 0)]);
        ts.pes(avc::PID, 3600, &es0, 184);
        // Image 1 : faute dans sa 2e tranche, puis plus de `MAX_AU_BYTES` : ignorée.
        let mut big = avc::es(&[
            avc::aud(),
            avc::slice(false, 0, 1),
            avc::slice(false, 5000, 1),
        ]);
        big.resize(MAX_AU_BYTES + 1000, 0xA5);
        ts.pes(avc::PID, 7200, &big, 184);
        ts.pes(avc::PID, 10800, &avc::p(2), 184);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(all(&idx, avc::PID).len(), 2);
        assert!(sink.messages.iter().any(|m| m.id == "ts-au-too-large"));
        let syn = syntax_of(&sink);
        assert_eq!(syn.len(), 1, "{syn:?}");
        assert_eq!(syn[0].id, "syn-h264-slice-first-mb");
        // Rattachée à l'entrée suivante (l'image 2, rang 1).
        assert_eq!(syn[0].decode_idx, Some(1));
    }

    #[test]
    fn index_only_level_writes_param_sets_and_no_syntax_message() {
        let data = sps_in_third_packet(3).bytes();
        let sps = avc::sps(3);
        for level in [SyntaxLevel::IndexOnly, SyntaxLevel::Full] {
            let src = MemSource::new(data.clone());
            let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
            let mut sink = VecSink::default();
            let opts = IndexOptions {
                syntax: level,
                ..IndexOptions::default()
            };
            index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false)).unwrap();
            assert_eq!(
                syntax_of(&sink).is_empty(),
                level == SyntaxLevel::IndexOnly,
                "{level:?}"
            );
            let rows = out.store().param_sets_at(u32::from(avc::PID), 5).unwrap();
            assert_eq!(rows.len(), 2, "{level:?} {rows:?}");
            assert_eq!((rows[0].kind, rows[0].decode_idx), (ParamKind::Sps, 0));
            assert_eq!(
                (rows[1].kind, rows[1].dep),
                (ParamKind::Pps, Some(rows[0].serial))
            );
            assert_eq!(rows[0].bytes, sps);
            // TS : octet 0x47 du paquet qui porte le 1er octet du jeu (le 3e paquet vidéo).
            assert_eq!(rows[0].offset, 4 * 188);
        }
    }

    #[test]
    fn trailing_parameter_set_takes_the_entry_count() {
        let mut ts = Ts::default();
        ts.avc_tables();
        let es0 = avc::es(&[avc::aud(), avc::sps(0), avc::pps(0), avc::slice(true, 0, 0)]);
        ts.pes(avc::PID, 3600, &es0, 184);
        ts.pes(avc::PID, 7200, &avc::p(1), 184);
        // PPS 1 après la dernière image : aucune entrée ne le porte.
        ts.pes(avc::PID, 10800, &avc::es(&[avc::pps(1)]), 184);
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(all(&idx, avc::PID).len(), 2);
        let rows = idx.store().param_sets_at(u32::from(avc::PID), 2).unwrap();
        let ids: Vec<(ParamKind, u8, u32)> =
            rows.iter().map(|r| (r.kind, r.id, r.decode_idx)).collect();
        assert_eq!(
            ids,
            [
                (ParamKind::Sps, 0, 0),
                (ParamKind::Pps, 0, 0),
                (ParamKind::Pps, 1, 2)
            ]
        );
    }

    /// F8 : en niveau complet, les messages de syntaxe vont dans une analyse `Syntax` ouverte au
    /// lancement et close à la fin ; en lecture d'index seule, aucune analyse n'est ouverte.
    #[test]
    fn ts_file_writes_syntax_messages_in_a_syntax_run() {
        use ma_store::{MessageFilter, PageFrom, RunKind, RunStatus};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sps.ts");
        std::fs::write(&path, sps_in_third_packet(3).bytes()).unwrap();
        for level in [SyntaxLevel::Full, SyntaxLevel::IndexOnly] {
            let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
            let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
            let file = ma_io::Source::File(ma_io::FileSource::open(&path).unwrap());
            let mut f = crate::TsFile::start_with_syntax(
                file,
                PacketFormat::Ts188,
                0,
                Arc::clone(&store),
                Vec::new(),
                level,
            );
            f.join().unwrap();
            let msgs = store
                .messages(&MessageFilter::default(), PageFrom::Start, 100)
                .unwrap();
            let syn: Vec<_> = msgs.iter().filter(|m| m.family == Family::Syntax).collect();
            let rows = store.param_sets_at(u32::from(avc::PID), 0).unwrap();
            assert_eq!(rows.len(), 2);
            if level == SyntaxLevel::Full {
                let run = store.current_run(RunKind::Syntax).unwrap();
                assert_eq!(syn.len(), 1, "{msgs:?}");
                assert_eq!(syn[0].run, run);
                let info = store.run_info(RunKind::Syntax).unwrap().unwrap();
                assert_eq!((info.run, info.status), (run, RunStatus::Complete));
            } else {
                assert!(syn.is_empty(), "{msgs:?}");
                assert_eq!(store.current_run(RunKind::Syntax), None);
            }
        }
    }

    /// `VmHWM` du processus, en octets.
    fn vm_hwm() -> u64 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
        let kib: u64 = line
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.parse().ok())
            .unwrap();
        kib * 1024
    }

    /// Relève `VmHWM` quand l'indexeur a lu `at` débuts de PES vidéo, puis à la fin.
    struct HwmProbe {
        seen: u32,
        at: u32,
        marks: Arc<Mutex<Vec<u64>>>,
    }

    impl PacketObserver for HwmProbe {
        fn event(&mut self, ev: &ScanEvent<'_>, _arrival: Option<i64>) {
            if let ScanEvent::Packet(p) = ev
                && p.packet.header.pid == avc::PID
                && p.packet.header.pusi
            {
                self.seen += 1;
                if self.seen == self.at {
                    self.marks.lock().unwrap().push(vm_hwm());
                }
            }
        }

        fn publish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
            Ok(())
        }

        fn finish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
            self.marks.lock().unwrap().push(vm_hwm());
            Ok(())
        }

        fn abort(&mut self, _: RunStatus) {}
    }

    /// Review Focus 3 : chaque tranche d'un long flux cite un PPS absent, différent de celui de
    /// la tranche précédente (identifiants 1 à 255 en boucle : plus que la table de D4 c). Le
    /// rapport reste borné par la sourdine, le total est exact, la mémoire ne croît pas.
    #[test]
    fn syntax_flood_stays_bounded() {
        use ma_store::{MessageFilter, RunKind};
        const IMAGES: u32 = 20_000;
        let mut ts = Ts::default();
        ts.avc_tables();
        for i in 0..IMAGES {
            let pps = 1 + i % 255;
            let es = avc::es(&[avc::aud(), avc::slice_bits(false, 0, pps, u64::from(i))]);
            ts.pes(avc::PID, 3600 * u64::from(i + 1), &es, 184);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flood.ts");
        std::fs::write(&path, ts.bytes()).unwrap();
        drop(ts);
        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
        let marks = Arc::new(Mutex::new(Vec::new()));
        let probe = HwmProbe {
            seen: 0,
            at: IMAGES / 2,
            marks: Arc::clone(&marks),
        };
        let mut f = crate::TsFile::start_with_syntax(
            ma_io::Source::File(ma_io::FileSource::open(&path).unwrap()),
            PacketFormat::Ts188,
            0,
            Arc::clone(&store),
            vec![Box::new(probe)],
            SyntaxLevel::Full,
        );
        f.join().unwrap();
        assert_eq!(
            f.index().with_video(avc::PID, VideoIndex::published),
            Some(IMAGES)
        );
        let filter = MessageFilter {
            ids: vec!["syn-h264-slice-pps-missing".into()],
            ..MessageFilter::default()
        };
        let groups = store.message_groups(&filter).unwrap();
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].stored, u64::from(ma_store::DEFAULT_MUTE_AFTER));
        assert_eq!(groups[0].total, u64::from(IMAGES));
        assert_eq!(groups[0].pid, Some(avc::PID));
        // Dans l'analyse `Syntax`, close.
        let info = store.run_info(RunKind::Syntax).unwrap().unwrap();
        assert_eq!(info.status, RunStatus::Complete);
        let marks = marks.lock().unwrap().clone();
        assert_eq!(marks.len(), 2, "{marks:?}");
        let grown = marks[1].saturating_sub(marks[0]);
        eprintln!(
            "VmHWM : {} Kio à {} images, {} Kio à {IMAGES} (+{} Kio)",
            marks[0] >> 10,
            IMAGES / 2,
            marks[1] >> 10,
            grown >> 10
        );
        assert!(grown < 8 << 20, "VmHWM +{} Kio", grown >> 10);
    }

    /// `Cause::loss` cite le 1er paquet reçu sur le PID après le trou, même sans octet d'ES :
    /// ici le paquet du PUSI de l'image 4, dont l'en-tête PES déborde sur le paquet suivant.
    #[test]
    fn loss_cause_is_the_first_packet_received_after_the_gap() {
        let mut ts = Ts::default();
        ts.avc_tables();
        let es0 = avc::es(&[avc::aud(), avc::sps(0), avc::pps(0), avc::slice(true, 0, 0)]);
        ts.pes(avc::PID, 3600, &es0, 184);
        ts.pes(avc::PID, 7200, &avc::p(1), 184);
        // Image 2 : 2e tranche fautive, sur deux paquets ; son dernier paquet sera perdu.
        let mut es2 = avc::es(&[
            avc::aud(),
            avc::slice(false, 0, 2),
            avc::slice(false, 5000, 2),
        ]);
        es2.resize(300, 0xA5);
        ts.pes(avc::PID, 10800, &es2, 184);
        let lost = ts.packets.len() - 1;
        // Image 3 : le 1er paquet ne porte que 10 octets d'en-tête PES.
        ts.pes(avc::PID, 14400, &avc::p(3), 10);
        ts.packets.remove(lost);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        let entries = all(&idx, avc::PID);
        assert_eq!(entries.len(), 4);
        assert!(entries[2].1.damaged);
        let syn = syntax_of(&sink);
        let m: Vec<_> = syn.iter().filter(|m| m.decode_idx == Some(2)).collect();
        assert_eq!(m.len(), 1, "{syn:?}");
        // Le paquet du PUSI prend le rang du paquet retiré.
        assert_eq!(m[0].cause, Some(Cause::loss(lost as u64)));
    }

    /// Plus de 4 096 jeux distincts avant la 1re tranche (PPS 0 de deux contenus en
    /// alternance, D4 a ne compare qu'au précédent) : la file du découpeur déborde. Pas de
    /// panique ; un message `syn-events-lost` porte le nombre d'événements perdus.
    #[test]
    fn lost_framer_events_are_reported() {
        let mut ts = Ts::default();
        ts.avc_tables();
        let mut units = vec![avc::sps(0)];
        for i in 0..5000u32 {
            units.push(avc::pps_qp(0, i % 2));
        }
        units.push(avc::slice(true, 0, 0));
        ts.pes(avc::PID, 3600, &avc::es(&units), 184);
        ts.pes(avc::PID, 7200, &avc::p(1), 184);
        let (idx, sink, r, _) = run(ts.bytes());
        r.unwrap();
        assert_eq!(all(&idx, avc::PID).len(), 2);
        let lost: Vec<_> = sink
            .messages
            .iter()
            .filter(|m| m.id == "syn-events-lost")
            .collect();
        assert_eq!(lost.len(), 1, "{lost:?}");
        assert_eq!(
            (lost[0].family, lost[0].pid),
            (Family::Syntax, Some(avc::PID))
        );
        let count = lost[0].params.iter().find_map(|(k, v)| match (*k, v) {
            ("count", Param::UInt(n)) => Some(*n),
            _ => None,
        });
        assert!(count.is_some_and(|n| n > 0), "{lost:?}");
        // Sans débordement, aucun message.
        let (_, sink, r, _) = run(sps_in_third_packet(0).bytes());
        r.unwrap();
        assert!(sink.messages.iter().all(|m| m.id != "syn-events-lost"));
    }

    /// F8 : une analyse `Syntax` refusée par la base n'est pas remplacée en silence par
    /// l'analyse 0 : l'indexation échoue sur cette erreur.
    #[test]
    fn refused_syntax_run_fails_the_indexing() {
        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
        store.discard();
        assert!(matches!(
            OwnedSink::for_store(&store, SyntaxLevel::Full, 0),
            Err(StoreError::Discarded)
        ));
        assert!(OwnedSink::for_store(&store, SyntaxLevel::IndexOnly, 0).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sps.ts");
        std::fs::write(&path, sps_in_third_packet(0).bytes()).unwrap();
        let mut f = crate::TsFile::start(
            ma_io::Source::File(ma_io::FileSource::open(&path).unwrap()),
            PacketFormat::Ts188,
            0,
            Arc::clone(&store),
        );
        assert!(matches!(
            f.join(),
            Err(IndexError::Store(StoreError::Discarded))
        ));
        assert_eq!(f.index().with_video(avc::PID, VideoIndex::published), None);
    }

    // ------------------------------------------------------------ D13 : octet de synchro faux

    /// Flux MPEG-2 de 40 images (I toutes les 10, 7 paquets chacune), PID vidéo 0x100 porteur du
    /// PCR, et numéros des paquets vidéo à début de PES.
    fn sync_stream() -> (Ts, Vec<usize>) {
        const PID: u16 = 0x100;
        let mut ts = Ts::default();
        ts.tables(0, PID, PID);
        let mut starts = Vec::new();
        for n in 0..40u64 {
            starts.push(ts.packets.len());
            let pct = if n % 10 == 0 { 1 } else { 2 };
            // Bourrage de fin : une image sur 7 paquets, plus que la plus longue suite lue.
            let mut es = au(pct, 3);
            es.extend([0x55; 1000]);
            ts.pes(PID, 3600 * n, &es, 184);
        }
        (ts, starts)
    }

    /// Images indexées du PID 0x100 et nombre d'images abîmées, sur `ts` modifié par `edit`.
    fn sync_pictures(edit: impl FnOnce(&mut Vec<[u8; 188]>)) -> (usize, usize) {
        let (n, damaged, _) = sync_index(edit);
        (n, damaged)
    }

    /// Images relues : (PTS, abîmée, octets relus par `read_es`).
    type Pictures = Vec<(i64, bool, Vec<u8>)>;

    /// Comme [`sync_pictures`], avec chaque image relue par `read_es`.
    fn sync_index(edit: impl FnOnce(&mut Vec<[u8; 188]>)) -> (usize, usize, Pictures) {
        let (mut ts, _) = sync_stream();
        edit(&mut ts.packets);
        let (idx, _, r, src) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, 0x100);
        let bytes = e
            .iter()
            .map(|(f, a)| {
                let mut buf = Vec::new();
                crate::read_es(&src, PacketFormat::Ts188, 0x100, a.start, a.end, &mut buf).unwrap();
                (f.pts, a.damaged, buf)
            })
            .collect();
        (e.len(), e.iter().filter(|(_, a)| a.damaged).count(), bytes)
    }

    #[test]
    fn bad_sync_run_with_a_consistent_header_is_read() {
        let (_, starts) = sync_stream();
        let clean = sync_index(|_| {});
        assert_eq!((clean.0, clean.1), (40, 0));
        // Un créneau seul, puis deux consécutifs (début de PES et suite), puis le plafond ;
        // au début d'une image, au milieu, et à cheval sur la fin d'une image (suite ouverte à
        // la borne de la relecture). La relecture (`read_es`, contrôle de syntaxe, décodage)
        // rend les mêmes octets que l'indexation.
        for at in [starts[20], starts[20] + 1, starts[21] - 2] {
            for len in [1, 2, MAX_BAD_SYNC_RUN] {
                let got = sync_index(|p| {
                    for slot in &mut p[at..at + len] {
                        slot[0] = 0;
                    }
                });
                assert_eq!(got, clean, "suite de {len} au paquet {at}");
            }
        }
    }

    #[test]
    fn bad_sync_run_longer_than_the_cap_is_skipped() {
        let (_, starts) = sync_stream();
        let at = starts[20];
        // La suite ne touche que l'image 20 (pas le début de la 21).
        assert!(at + MAX_BAD_SYNC_RUN < starts[21], "{starts:?}");
        let clean = sync_index(|_| {}).2;
        let (n, damaged, got) = sync_index(|p| {
            for slot in &mut p[at..=at + MAX_BAD_SYNC_RUN] {
                slot[0] = 0;
            }
        });
        // Sautée entière : l'image 20 perd son début, elle seule ; ses octets reçus lui restent.
        assert_eq!(n, 40, "{damaged} abîmées");
        let lost = got.iter().find(|g| g.0 == clean[20].0).unwrap();
        assert!(lost.1 && lost.2.len() < clean[20].2.len());
        // Les images non touchées se relisent comme dans le flux sain.
        let mut same = 0;
        for (pts, hurt, bytes) in &got {
            let c = clean.iter().find(|c| c.0 == *pts).unwrap();
            if !hurt {
                assert_eq!(bytes, &c.2, "PTS {pts}");
                same += 1;
            }
        }
        // Elle et celle d'avant la perte sont marquées ; les 38 autres se relisent à l'identique.
        assert_eq!((same, damaged), (38, 2));
    }

    /// Créneau `transport_error_indicator` ou à `adaptation_field_control` réservé (0) au milieu
    /// d'une image : sauté, même avec un compteur dans la chaîne. Le paquet vidéo suivant révèle
    /// donc la perte (`ts-cc-gap`) et l'image est abîmée ; lu, il aurait effacé l'historique du
    /// compteur (TEI) ou retiré ses octets en silence (afc 0).
    #[test]
    fn bad_sync_slot_with_tei_or_reserved_afc_is_skipped() {
        let (_, starts) = sync_stream();
        let at = starts[20] + 2;
        let tei = |p: &mut [u8; 188]| p[1] |= 0x80;
        // afc 0, compteur du paquet précédent (un paquet sans charge garde son compteur).
        let afc0 = |p: &mut [u8; 188]| {
            p[3] = (p[3] & 0xC0) | (p[3].wrapping_sub(1) & 0x0F);
        };
        for (name, edit) in [("TEI", &tei as &dyn Fn(&mut [u8; 188])), ("afc 0", &afc0)] {
            let (mut ts, _) = sync_stream();
            ts.packets[at][0] = 0;
            edit(&mut ts.packets[at]);
            let (idx, sink, r, _) = run(ts.bytes());
            r.unwrap();
            let gaps = sink
                .messages
                .iter()
                .filter(|m| m.id == "ts-cc-gap" && m.pid == Some(0x100))
                .count();
            assert_eq!(gaps, 1, "{name}");
            let e = all(&idx, 0x100);
            assert_eq!(e.len(), 40, "{name}");
            assert_eq!(e.iter().filter(|(_, a)| a.damaged).count(), 1, "{name}");
        }
    }

    #[test]
    fn bad_sync_slot_with_an_incoherent_header_is_skipped() {
        let (_, starts) = sync_stream();
        // Compteur de continuité faux : sauté (l'image qu'il commence est perdue, et comptée).
        let at = starts[20];
        let (n, _) = sync_pictures(|p| {
            p[at][0] = 0;
            p[at][3] = (p[at][3] & 0xF0) | (p[at][3].wrapping_add(5) & 0x0F);
        });
        assert_eq!(n, 40);
        // PID jamais vu : le 1er paquet vidéo, sauté (la 1re image n'a plus que sa fin).
        let first = starts[0];
        let (n, damaged) = sync_pictures(|p| p[first][0] = 0);
        assert_eq!((n, damaged), (40, 1));
    }

    /// Relecture sans historique du PID (`read_es` d'une plage qui commence au créneau faux) :
    /// le créneau n'est lu que s'il est lisible en soi. Lisible, la plage rend les octets de
    /// l'image ; TEI ou `afc` 0, il est sauté et la relecture reprend au paquet suivant du PID
    /// (ES en cours) : la fin de l'image seule.
    #[test]
    fn bad_sync_slot_without_history_is_read_only_if_readable() {
        let (ts, starts) = sync_stream();
        let at = starts[20];
        let (idx, _, r, _) = run(ts.bytes());
        r.unwrap();
        let e = all(&idx, 0x100);
        let (start, end) = (e[20].1.start, e[20].1.end);
        assert_eq!(start.packet_offset, at as u64 * 188);
        let read = |edit: &dyn Fn(&mut [u8; 188])| {
            let (mut ts, _) = sync_stream();
            ts.packets[at][0] = 0;
            edit(&mut ts.packets[at]);
            let src = MemSource::new(ts.bytes());
            let mut buf = Vec::new();
            crate::read_es(&src, PacketFormat::Ts188, 0x100, start, end, &mut buf).unwrap();
            buf
        };
        let clean = {
            let src = MemSource::new(ts.bytes());
            let mut buf = Vec::new();
            crate::read_es(&src, PacketFormat::Ts188, 0x100, start, end, &mut buf).unwrap();
            buf
        };
        assert!(clean.starts_with(&[0, 0, 1]), "{:?}", &clean[..8]);
        assert_eq!(read(&|_| {}), clean, "lisible");
        let tei = |p: &mut [u8; 188]| p[1] |= 0x80;
        let afc0 = |p: &mut [u8; 188]| p[3] &= 0xCF;
        for (name, edit) in [("TEI", &tei as &dyn Fn(&mut [u8; 188])), ("afc 0", &afc0)] {
            // Sauté : la suite de l'image, depuis le 2e paquet (lu, il ne rendrait rien).
            let got = read(edit);
            assert!(
                !got.is_empty() && got.len() < clean.len(),
                "{name} : {} octets",
                got.len()
            );
            assert!(clean.ends_with(&got), "{name}");
        }
    }
}
