//! Arbres syntaxiques d'une image à la demande ([`SyntaxAccess`]), pour un TS, un ES brut et une
//! piste vidéo MP4/MOV ;
//! données de séquence et d'image ([`SyntaxAccess::data`], [`SyntaxAccess::stats`],
//! [`SyntaxAccess::seq_size`]), séquences et leurs faits typés ([`SyntaxAccess::sequences`],
//! [`SyntaxAccess::facts`]).
//!
//! [`SyntaxAccess::frame`] relit l'entrée d'index (`AuSource::read_au`), les jeux de paramètres
//! de l'entrée (`Store::param_sets_for`, voie des requêtes ; voie donnée par
//! [`SyntaxAccess::frame_on`] et [`SyntaxAccess::data_on`] : ceux en vigueur à l'entrée
//! précédente et ceux qu'elle porte, D10 de M5) et rend [`ma_es::au_syntax`]. Rien n'est gardé
//! entre deux appels : un saut avant ou arrière donne les jeux de l'image demandée, jamais « le
//! dernier lu ».
//!
//! Correspondance avec le fichier : en ES brut, octet du fichier = début de l'entrée +
//! `AuUnit::offset` + octet dans l'unité. En TS, la vue hexadécimale montre les octets de l'ES
//! ([`FrameSyntax::au`]) ; la position de chaque octet dans les paquets relève de la fenêtre de
//! paquets (M10). En MP4/MOV ([`SyntaxAccess::bmff`]), les octets et les offsets des arbres sont
//! ceux de l'**AU convertie** en Annex B (codes de début de 4 octets à la place des longueurs,
//! jeux de l'entrée insérés devant un point d'accès : [`FrameSyntax::inserted`]), pas ceux de
//! l'échantillon dans le fichier ; un jeu inséré a pour offset celui de sa boîte `avcC`/`hvcC`
//! ([`SyntaxAccess::is_inserted_set`]).
//!
//! POC (D8 de M4) : calculé depuis le dernier point de reprise de l'index
//! (`rap != RapKind::None` ; HEVC, IRAP seulement : [`starts_poc`] ; l'entrée 0 à défaut), avec
//! l'état d'un décodeur qui démarre là, sur
//! au plus [`MAX_POC_WALK`] images. Le dernier parcours est gardé (un seul, sous verrou) : une
//! demande plus loin dans la même séquence le prolonge. Le parcours est **annulable** : le jeton
//! est consulté pendant l'attente de son verrou (tenu par un autre appel), entre deux entrées
//! lues et entre deux entrées examinées à la recherche du point de reprise ; une demande annulée
//! rend [`SyntaxError::Cancelled`] et laisse le parcours gardé tel qu'il était avant elle.
//!
//! **Pendant l'indexation** : une entrée est lisible dès sa publication (en mémoire), une ligne
//! `param_sets` seulement quand l'écrivain a validé son lot. Une entrée dont les lignes ne sont
//! pas encore validées (`decode_idx ≥ Store::committed_frames`) n'a pas de réponse :
//! [`SyntaxAccess::frame`], [`SyntaxAccess::data`] et [`SyntaxAccess::seq_size`] rendent
//! [`SyntaxError::NotCommitted`] (jamais un arbre fait de jeux incomplets), et aucun parcours de
//! POC n'est construit ni gardé sur elle.
//!
//! **Accès de fond** ([`crate::MediaFile::syntax_background`], export d'une vue) : les octets
//! des AU sont relus par le lecteur des passes de fond (lecteur direct du fichier enveloppé par
//! `background_reader`, barrière de navigation de `ma-engine`), jamais par le cache de blocs de
//! la navigation ; la position des entrées est lue sur la voie des analyses de la base
//! ([`ReadLane::Analysis`]). Chaque accès de fond a son propre parcours de POC : il ne prend
//! jamais le verrou du parcours de l'écran et ne remplace jamais le parcours gardé par l'écran.
//!
//! **Entrée aux lignes coupées** (plus de `ma_store::MAX_OWN_SETS` jeux portés, flux hostile) :
//! les jeux en vigueur à sa fin ne peuvent pas être dits ; son arbre est rendu non
//! interprétable, sans jeux actifs. Ses données (séquence, grilles, POC, taille) ne dépendent
//! que des jeux en vigueur avant sa 1re unité et de ses octets, qui portent ses propres jeux :
//! elles sont rendues, et un parcours de POC peut partir d'elle, si ces jeux sont connus (une
//! ligne gardée est située dans l'entrée : voir `split_own`) ; sinon elles sont absentes et
//! aucun parcours ne part d'elle.

use ma_core::facts::{HdrNature, MAX_SEQUENCES, Sequence, Sequences, VideoFacts};
use ma_core::{
    AuReadError, AuSource, Codec, FrameEntry, Integrity, LostWhy, PTS_HZ, ParamKind, PicInfo,
    PictureType, PtsOrder, RapKind, Ratio, SeqInfo, SliceGrid, StampSource, TileGrid,
};
use ma_es::{
    ActiveIds, AuData, AuSyntax, ContainerHdr, PocWalker, StoredParam, active_ids, au_data,
    au_syntax, sps_vps_id, video_facts,
};
use ma_io::{IoError, IoStats, ReadAt};
use ma_store::{ParamSetRow, ParamSetsFor, ReadLane, Store, StoreError};
use ma_ts::{AuInfo, MAX_AU_BYTES, TsAuSource, io_read_error, store_read_error};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use crate::bmff::{BmffAuSource, BmffSample};
use crate::es_file::{AU_TOO_LARGE, EsAuInfo, EsAuSource, read_full};
use crate::pass_reader::{PassReader, SEGMENT_UNREACHABLE};

/// Échec d'une requête de [`SyntaxAccess`].
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError {
    #[error("image hors de l'index")]
    UnknownFrame,
    /// Lignes de l'entrée pas encore validées par l'écrivain.
    #[error("jeux de paramètres de l'image pas encore validés")]
    NotCommitted,
    /// Image perdue dont aucun octet n'est reçu : ni syntaxe, ni données.
    #[error("image perdue : aucun octet reçu")]
    StartLost,
    /// Jeton d'annulation levé.
    #[error("requête annulée")]
    Cancelled,
    /// Lecture de l'AU en échec (fichier tronqué ou modifié, base supprimée, autre).
    #[error(transparent)]
    Read(#[from] AuReadError),
    #[error(transparent)]
    Store(#[from] StoreError),
}
/// Syntaxe d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSyntax {
    pub entry: FrameEntry,
    /// Des octets de l'entrée ont été perdus (TS : rupture de continuité, TEI, brouillage).
    pub damaged: bool,
    /// Octets de l'entrée (vue hexadécimale).
    pub au: Vec<u8>,
    pub syntax: AuSyntax,
    /// Octets de `au` insérés par la conversion d'un échantillon MP4 (jeux de paramètres de
    /// l'entrée d'échantillon) ; `None` sans insertion (TS, ES brut).
    pub inserted: Option<std::ops::Range<u32>>,
}

/// Images lues au plus pour calculer un POC (D8) : au-delà du point de reprise, `poc = None`.
pub const MAX_POC_WALK: u32 = 4_096;

/// Données de séquence de la piste (DATA.SEQ.01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeqStats {
    /// Entrées publiées.
    pub frames: u32,
    /// 90 kHz ; `None` sans horodatage ni fréquence d'images.
    pub duration: Option<i64>,
    /// Octets des entrées × 8 / durée, en bit/s.
    pub mean_bps: Option<u64>,
    /// Entrées au début perdu, comprises dans `frames` et dont les octets reçus comptent dans
    /// `mean_bps` ; `None` : aucune.
    pub start_lost: Option<u32>,
}

/// Données d'une image (DATA.PIC.01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameData {
    pub entry: FrameEntry,
    /// Le PTS de l'entrée est inconnu : `entry.pts` n'est qu'une clé interne.
    pub undated: bool,
    /// Octets de l'entrée.
    pub size: u32,
    /// `PicOrderCntVal` (D8) ; `None` en MPEG-2, pour une image non interprétable, ou à plus de
    /// [`MAX_POC_WALK`] images du point de reprise.
    pub poc: Option<i32>,
    pub pic: PicInfo,
    pub seq: Option<SeqInfo>,
    /// Grilles des tranches : une par image codée de l'entrée (2 pour une paire de champs).
    pub grids: Vec<SliceGrid>,
    /// HEVC : tiles de l'image.
    pub tiles: Option<TileGrid>,
}

/// Octets d'un paquet TS au plus (204 : avec parité).
const PACKET_MAX: u64 = 204;

/// Intervalle de consultation de l'annulation pendant l'attente du verrou du parcours de POC,
/// tenu par un autre appel.
const WALK_LOCK_POLL: Duration = Duration::from_millis(1);

/// Entrées lues au plus par [`SyntaxAccess::stats`] pour trouver la fréquence d'images.
const STATS_PROBE: u32 = 16;

/// Lignes `param_sets` lues par page : 64 Kio au plus chacune, donc 4 Mio par page.
pub(crate) const SETS_PAGE: u32 = 64;

/// Entrées lues au plus pour trouver une image interprétable : 1re image d'une séquence
/// ([`SyntaxAccess::facts`]), image qui dit le SPS actif ([`SyntaxAccess::sequences`]).
const SEQUENCE_PROBE: u32 = 16;

/// Genre du jeu qui porte la séquence.
fn sequence_kind(codec: Codec) -> ParamKind {
    match codec {
        Codec::Mpeg2 => ParamKind::Mpeg2Sequence,
        Codec::H264 | Codec::Hevc => ParamKind::Sps,
    }
}

/// Contenu des jeux de séquence actifs : HEVC, VPS (s'il est reçu) et SPS ; H.264, SPS ; MPEG-2,
/// bloc de séquence. Le PPS n'en fait pas partie (P3 de M8e).
#[derive(PartialEq, Eq)]
struct SequenceKey {
    vps: Option<Vec<u8>>,
    sps: Vec<u8>,
}

/// Parcours des jeux d'une piste, pour délimiter ses séquences.
struct SequenceScan {
    codec: Codec,
    /// Dernière ligne reçue de chaque (genre, identifiant).
    in_force: HashMap<(ParamKind, u8), ParamSetRow>,
    current: Option<SequenceKey>,
    out: Sequences,
}

impl SequenceScan {
    fn new(codec: Codec) -> SequenceScan {
        SequenceScan {
            codec,
            in_force: HashMap::new(),
            current: None,
            out: Sequences::default(),
        }
    }

    /// Reçoit la ligne `row` d'une image de codec `codec`. Un changement de codec (nouvel init)
    /// oublie les jeux de l'ancien : la séquence suivante est nouvelle.
    fn receive(&mut self, codec: Codec, row: ParamSetRow) {
        if codec != self.codec {
            self.codec = codec;
            self.in_force.clear();
            self.current = None;
        }
        self.in_force.insert((row.kind, row.id), row);
    }

    fn sequence_ids(&self) -> impl Iterator<Item = u8> + '_ {
        let kind = sequence_kind(self.codec);
        self.in_force
            .keys()
            .filter(move |(k, _)| *k == kind)
            .map(|&(_, id)| id)
    }

    /// Plusieurs identifiants reçus : seule la tranche dit lequel est actif.
    fn ambiguous(&self) -> bool {
        self.sequence_ids().nth(1).is_some()
    }

    /// Le seul jeu de séquence reçu.
    fn only(&self) -> Option<ActiveIds> {
        let sps = self.sequence_ids().next().filter(|_| !self.ambiguous())?;
        let vps = (self.codec == Codec::Hevc)
            .then(|| self.in_force.get(&(ParamKind::Sps, sps)))
            .flatten()
            .and_then(|r| sps_vps_id(&r.bytes));
        Some(ActiveIds { vps, sps })
    }

    /// Les jeux `ids` sont actifs à l'image `decode_idx` : ouvre une séquence si leur contenu
    /// change.
    fn active(&mut self, decode_idx: u32, ids: ActiveIds) {
        let bytes = |kind, id| self.in_force.get(&(kind, id)).map(|r| &r.bytes);
        let Some(sps) = bytes(sequence_kind(self.codec), ids.sps) else {
            return;
        };
        let vps = ids.vps.and_then(|id| bytes(ParamKind::Vps, id));
        if let Some(c) = &self.current
            && c.sps == *sps
            && c.vps.as_ref() == vps
        {
            return;
        }
        let key = SequenceKey {
            vps: vps.cloned(),
            sps: sps.clone(),
        };
        self.current = Some(key);
        if self.out.list.len() >= MAX_SEQUENCES {
            self.out.truncated = true;
            return;
        }
        self.out.list.push(Sequence {
            index: u32::try_from(self.out.list.len()).unwrap_or(u32::MAX),
            first: decode_idx,
            last: decode_idx,
        });
    }

    /// Séquences, la dernière étendue jusqu'à la dernière des `frames` images.
    fn finish(self, frames: u32) -> Sequences {
        let mut out = self.out;
        let mut end = frames;
        for s in out.list.iter_mut().rev() {
            s.last = end.saturating_sub(1).max(s.first);
            end = s.first;
        }
        out
    }
}

/// Parcours de POC gardé : point de reprise, dernière entrée lue et son POC.
#[derive(Clone)]
struct Walk {
    start: u32,
    pos: Option<u32>,
    poc: Option<i32>,
    walker: PocWalker,
}

/// Lignes `param_sets` vues comme jeux stockés.
pub(crate) fn stored(rows: &[ParamSetRow]) -> Vec<StoredParam<'_>> {
    rows.iter()
        .map(|r| StoredParam {
            kind: r.kind,
            id: r.id,
            serial: r.serial,
            dep: r.dep,
            decode_idx: r.decode_idx,
            offset: r.offset,
            bytes: &r.bytes,
        })
        .collect()
}

/// `serial` du seul jeu de séquence (SPS ; MPEG-2 : bloc de séquence) en vigueur à la fin de
/// l'entrée dont `sets` sont les jeux ; `None` s'il n'y en a aucun, ou plusieurs identifiants
/// (le jeu actif dépend alors de la tranche).
fn seq_key(codec: Codec, sets: &ParamSetsFor) -> Option<u32> {
    let kind = sequence_kind(codec);
    let mut rows = sets
        .before
        .iter()
        .chain(&sets.own)
        .filter(|r| r.kind == kind);
    let first = rows.next()?;
    rows.try_fold(first.serial, |max, r| {
        (r.id == first.id).then_some(max.max(r.serial))
    })
}

/// Sépare les lignes de l'entrée par leur **position** dans le fichier (D10 de M5, revue de la
/// Tâche 5) : celles situées avant son 1er octet (`start`, dans l'unité de
/// `ParamSetRow::offset`) rejoignent `before`, en vigueur avant sa 1re unité ; les autres
/// restent dans `own`, lues dans l'ordre du flux. Jamais par comparaison d'octets : un jeu hors
/// de l'entrée répété à l'identique dans l'entrée (sans nouvelle ligne), ou une unité réduite à
/// son en-tête, ne peuvent pas être pris l'un pour l'autre.
///
/// Pas de borne de fin. `SyntaxEvents::attach` ne rattache une ligne à l'entrée N que si son
/// octet d'ES précède la fin de N. La borne de la file d'événements (`SyntaxEvents::bound`,
/// plus de 4 096 événements ou 4 Mio de jeux en attente : flux hostile) rattache les plus
/// anciens à l'entrée à venir sans les situer, mais elle s'applique après les entrées du même
/// `push`, et le découpeur ne rend les événements d'une AU qu'après la frontière de la
/// précédente (`ma_es`, événements retenus jusqu'à la 1re tranche) : un jeu chassé appartient
/// à l'AU en cours, qui sera l'entrée à venir, ou à une AU écartée avant elle, dont il précède
/// alors le 1er octet (rangé dans `before`). Une borne de fin ne ferait que mal classer, en TS,
/// un jeu du dernier PES de l'entrée dont l'en-tête couvre plusieurs paquets : la fin de
/// l'entrée est ancrée au paquet du PUSI, la ligne au paquet qui porte le jeu. Sans position
/// connue (`start` absent), toutes restent dans `own`.
///
/// Lignes coupées (`truncated`, plus de `ma_store::MAX_OWN_SETS`) : les lignes sont gardées par
/// `serial`, dans l'ordre du flux, et celles situées avant l'entrée la précèdent dans le flux.
/// Si une ligne gardée est située dans l'entrée, aucune ligne coupée n'est donc située avant
/// elle : `before` est complet ([`EntrySets::before_known`]). Seule exception, une ligne TS
/// dont l'indexeur n'a pas retrouvé le paquet (voir `SyntaxAccess::entry_start`) : coupée, elle
/// n'est pas appliquée avant la 1re unité, mais reste lue à sa place dans les octets de
/// l'entrée.
fn split_own(sets: ParamSetsFor, start: Option<u64>) -> EntrySets {
    let ParamSetsFor {
        mut before,
        own,
        truncated,
    } = sets;
    let Some(start) = start else {
        return EntrySets {
            sets: ParamSetsFor {
                before,
                own,
                truncated,
            },
            before_known: !truncated,
        };
    };
    let (own, outside): (Vec<_>, Vec<_>) = own.into_iter().partition(|r| r.offset >= start);
    before.extend(outside);
    EntrySets {
        before_known: !truncated || !own.is_empty(),
        sets: ParamSetsFor {
            before,
            own,
            truncated,
        },
    }
}

/// Jeux d'une entrée séparés par position ([`split_own`]).
struct EntrySets {
    sets: ParamSetsFor,
    /// Les jeux en vigueur avant la 1re unité de l'entrée (`sets.before`) sont tous connus :
    /// faux seulement si les lignes de l'entrée sont coupées et qu'aucune ligne gardée n'est
    /// située dans l'entrée (ou que sa position est inconnue).
    before_known: bool,
}

/// Le calcul du POC peut partir d'une entrée de point d'accès `rap`. Un point de reprise HEVC ne
/// commence pas de séquence vidéo codée : le compte de ses images y continue.
fn starts_poc(codec: Codec, rap: RapKind) -> bool {
    match rap {
        RapKind::None => false,
        RapKind::Recovery { .. } => codec != Codec::Hevc,
        _ => true,
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Cadence des images codées de [`SyntaxAccess::stats`].
#[derive(Clone, Copy)]
enum Rate {
    /// À rechercher (entrées validées encore trop peu nombreuses).
    Unknown,
    /// Fixée : celle de la 1re séquence lisible, absente si elle n'en donne pas, ou absente faute
    /// de séquence dans les [`STATS_PROBE`] premières entrées.
    Fixed(Option<Ratio>),
}

/// Source d'AU de la piste.
enum Source {
    Ts(TsAuSource),
    Es(EsAuSource),
    Bmff(BmffAuSource),
}

impl Source {
    fn au(&self) -> &dyn AuSource {
        match self {
            Source::Ts(s) => s,
            Source::Es(s) => s,
            Source::Bmff(s) => s,
        }
    }

    /// Entrées publiées, leurs octets d'ES, et combien ont leur début perdu, lus sous le même verrou
    /// de l'index.
    fn published_bytes(&self) -> (u32, u64, u32) {
        let whole = |(frames, bytes)| (frames, bytes, 0);
        match self {
            Source::Ts(s) => s
                .index()
                .with_video(s.pid(), |v| (v.published(), v.es_bytes(), v.start_lost()))
                .unwrap_or_default(),
            Source::Es(s) => whole(s.index().published_bytes()),
            Source::Bmff(s) => whole(s.index().published_bytes(s.track())),
        }
    }

    /// Entrée dont le PTS n'est qu'une clé interne.
    fn undated(&self, entry: &FrameEntry) -> Result<bool, StoreError> {
        let Source::Ts(s) = self else {
            return Ok(false);
        };
        let au = || s.index().au(s.pid(), entry.decode_idx);
        Ok(entry.start_lost && au()?.is_some_and(|a| a.pts_source == StampSource::Unknown))
    }
}

/// Lecture des octets des AU et de la position des entrées.
enum Bytes {
    /// Par la source de la piste (cache de blocs de la navigation, voie `Nav` de la base).
    Nav,
    /// Par le lecteur des passes de fond (voie `Analysis` de la base), voir le module.
    Background(Arc<dyn ReadAt>),
}

fn out_of_index() -> AuReadError {
    AuReadError::Other {
        kind: std::io::ErrorKind::InvalidInput,
        detail: "au-out-of-index".into(),
    }
}

/// Échec de la lecture du détail d'une entrée ([`SyntaxAccess::place`]) : rendu en
/// [`SyntaxError::Store`] pour l'arbre, les jeux et la taille de séquence (une erreur de la base
/// n'est pas une erreur d'E/S du fichier), en [`AuReadError`] pour la lecture des octets seule
/// (comme la source de la piste, `store_read_error`).
enum PlaceError {
    Store(StoreError),
    /// Entrée absente de l'index en base.
    OutOfIndex,
}

impl From<PlaceError> for AuReadError {
    fn from(e: PlaceError) -> Self {
        match e {
            PlaceError::Store(e) => store_read_error(&e),
            PlaceError::OutOfIndex => out_of_index(),
        }
    }
}

impl From<PlaceError> for SyntaxError {
    fn from(e: PlaceError) -> Self {
        match e {
            PlaceError::Store(e) => SyntaxError::Store(e),
            PlaceError::OutOfIndex => SyntaxError::Read(out_of_index()),
        }
    }
}

/// Détail d'une entrée dans l'index (position dans le fichier, état endommagé), lu en base une
/// fois par requête ([`Place`]) : pour ses octets, son état endommagé et le partage de ses jeux.
enum Placed {
    Ts(AuInfo),
    Es(EsAuInfo),
    Bmff(BmffSample),
}

impl Placed {
    /// 1er octet de l'entrée dans le fichier, dans l'unité de `ParamSetRow::offset`
    /// ([`split_own`]) : ES brut, octet ; TS, paquet (octet 0x47) où l'entrée commence. En TS,
    /// une ligne du paquet où l'entrée commence compte comme dans l'entrée (un jeu placé avant
    /// l'entrée dans ce même paquet est rattaché à l'entrée précédente, sauf écart entre les deux
    /// entrées dans ce paquet) ; une ligne dont l'indexeur n'a pas retrouvé le paquet (position
    /// d'un paquet antérieur) compte comme hors de l'entrée : elle est appliquée avant la 1re
    /// unité, puis relue à sa place. MP4 : 0, toutes les lignes de l'entrée restent les siennes
    /// (un jeu rattaché à un échantillon est dans son AU convertie : unité de l'échantillon, ou
    /// jeu inséré, dont la ligne porte l'offset de la boîte de configuration, avant ou après
    /// l'échantillon dans le fichier).
    fn start(&self) -> u64 {
        match self {
            Placed::Ts(a) => a.start.packet_offset,
            Placed::Es(a) => a.start,
            Placed::Bmff(_) => 0,
        }
    }

    /// Image perdue dont aucun octet n'est reçu (TS seulement).
    fn empty(&self) -> bool {
        matches!(self, Placed::Ts(a) if a.integrity.is_start_lost() && a.size == 0)
    }

    /// Pourquoi le début de l'entrée est perdu (TS seulement).
    fn start_lost(&self) -> Option<LostWhy> {
        match self {
            Placed::Ts(a) => match a.integrity {
                Integrity::StartLost(l) => Some(l.why),
                Integrity::Whole | Integrity::Damaged => None,
            },
            Placed::Es(_) | Placed::Bmff(_) => None,
        }
    }

    /// La perte a pu emporter ce qui vaut pour les images suivantes : l'image coupée par le début de la
    /// capture n'en est pas une.
    fn torn(&self) -> bool {
        self.damaged() && self.start_lost() != Some(LostWhy::CaptureStart)
    }

    /// Des octets de l'entrée ont été perdus (TS seulement).
    fn damaged(&self) -> bool {
        match self {
            Placed::Ts(a) => a.damaged,
            Placed::Es(_) | Placed::Bmff(_) => false,
        }
    }
}

/// Détail de l'entrée `decode_idx`, lu en base à la 1re demande puis gardé le temps d'une
/// requête ([`SyntaxAccess::place`]).
struct Place {
    decode_idx: u32,
    placed: Option<Placed>,
}

impl Place {
    fn new(decode_idx: u32) -> Place {
        Place {
            decode_idx,
            placed: None,
        }
    }
}

/// Ce que valent les faits d'une séquence ([`SyntaxAccess::rated_facts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsQuality {
    /// Ce qui en est absent l'est du flux.
    Sure,
    /// Des métadonnées absentes ont pu être perdues.
    Partial,
    /// Lus dans des jeux de paramètres qu'une perte a pu fausser.
    Doubtful,
}

/// Faits d'une séquence, ce qu'ils valent, et l'image d'où ils viennent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatedFacts {
    pub facts: VideoFacts,
    pub quality: FactsQuality,
    pub decode_idx: u32,
    /// Pourquoi une image de la séquence, la première dans ce cas, n'a pas son début, hors début de la
    /// capture : `quality` n'est alors jamais `Sure`.
    pub start_lost: Option<LostWhy>,
    /// Une autre image, abîmée ou illisible, a pu emporter ce qui manque.
    pub damaged: bool,
}

/// Ce que rend [`SyntaxAccess::read_facts`].
struct ReadFacts {
    read: SequenceFacts,
    decode_idx: u32,
    /// Voir [`RatedFacts::damaged`].
    damaged: bool,
}

/// Faits d'une séquence, selon ce que les pertes ont laissé d'elle ([`SyntaxAccess::facts_of`]).
pub(crate) enum SequenceFacts {
    /// Lus dans une image intacte ; ce qui en est absent l'est du flux.
    Sure(VideoFacts),
    /// Lus dans une image intacte ; des métadonnées absentes ont pu être perdues.
    Partial(VideoFacts),
    /// Lus dans des jeux de paramètres qu'une perte a pu fausser.
    Doubtful(VideoFacts),
    /// Aucune image interprétable.
    Unread,
}

impl SequenceFacts {
    /// Les faits lus, quoi qu'ils vaillent.
    fn any(self) -> Option<VideoFacts> {
        match self {
            SequenceFacts::Sure(f) | SequenceFacts::Partial(f) | SequenceFacts::Doubtful(f) => {
                Some(f)
            }
            SequenceFacts::Unread => None,
        }
    }
}

/// Octets du fichier que la lecture de l'entrée `au` d'un TS peut toucher : paquet de fin compris.
pub(crate) fn ts_range(au: &AuInfo) -> (u64, u64) {
    let last = PACKET_MAX.saturating_add(au.end.packet_offset);
    (au.start.packet_offset, last)
}

/// `au` porte un SPS et un PPS (MPEG-2 : un en-tête de séquence).
pub(crate) fn has_sets(codec: Codec, au: &[u8]) -> bool {
    let (mut sps, mut pps) = (false, codec == Codec::Mpeg2);
    for (_, u) in ma_es::units(codec, au) {
        match (codec, u[0]) {
            (Codec::H264, b) => (sps, pps) = (sps || b & 0x1F == 7, pps || b & 0x1F == 8),
            (Codec::Hevc, b) => {
                (sps, pps) = (sps || b >> 1 & 0x3F == 33, pps || b >> 1 & 0x3F == 34);
            }
            (Codec::Mpeg2, b) => sps |= b == 0xB3,
        }
    }
    sps && pps
}

/// Accès à la syntaxe d'une piste vidéo : codec, piste de la base, source d'AU, base.
pub struct SyntaxAccess {
    codec: Codec,
    /// Identifiant de piste de la base : PID d'un TS, `track_ID` d'un MP4, `ES_TRACK` d'un ES.
    track: u32,
    source: Source,
    bytes: Bytes,
    /// Passe de contrôle : un segment qu'elle a perdu rend ses images illisibles, sans l'arrêter.
    pass: Option<Arc<PassReader>>,
    store: Arc<Store>,
    /// AU lues par cet accès.
    reads: AtomicU64,
    walk: Mutex<Option<Walk>>,
    /// Fréquence d'images ; non fixée, elle est recherchée à chaque appel de
    /// [`SyntaxAccess::stats`].
    rate: Mutex<Rate>,
    /// Dernière taille rendue par [`SyntaxAccess::seq_size`] et le `serial` de son jeu.
    size: Mutex<Option<(u32, (u32, u32))>>,
    /// Séquences de la piste, et le nombre d'entrées validées qu'elles couvrent.
    sequences: Mutex<Option<(u32, Sequences)>>,
}

impl SyntaxAccess {
    fn new(codec: Codec, track: u32, source: Source, store: Arc<Store>) -> SyntaxAccess {
        SyntaxAccess {
            codec,
            track,
            source,
            bytes: Bytes::Nav,
            pass: None,
            store,
            reads: AtomicU64::new(0),
            walk: Mutex::new(None),
            rate: Mutex::new(Rate::Unknown),
            size: Mutex::new(None),
            sequences: Mutex::new(None),
        }
    }

    /// Piste vidéo `source` d'un TS (piste de la base : son PID).
    pub(crate) fn ts(source: TsAuSource, store: Arc<Store>) -> SyntaxAccess {
        let (codec, track) = (source.codec(), u32::from(source.pid()));
        SyntaxAccess::new(codec, track, Source::Ts(source), store)
    }

    /// Piste `track` d'un ES brut.
    pub(crate) fn es(source: EsAuSource, track: u32, store: Arc<Store>) -> SyntaxAccess {
        let codec = source.codec();
        SyntaxAccess::new(codec, track, Source::Es(source), store)
    }

    /// Piste vidéo `source` d'un fichier MP4/MOV (piste de la base : son `track_ID`). Les octets
    /// et les offsets des arbres sont ceux de l'AU convertie en Annex B (voir le module).
    pub(crate) fn bmff(source: BmffAuSource, store: Arc<Store>) -> SyntaxAccess {
        let (codec, track) = (source.codec(), source.track());
        SyntaxAccess::new(codec, track, Source::Bmff(source), store)
    }

    /// Vrai si `offset` (`ActiveParam::offset`, offset de la ligne d'un jeu) est celui d'une boîte
    /// de configuration (`avcC`, `hvcC`) de la piste : jeu inséré par la conversion d'un
    /// échantillon MP4, pas lu dans le flux. Toujours faux en TS et en ES brut.
    #[must_use]
    pub fn is_inserted_set(&self, offset: u64) -> bool {
        match &self.source {
            Source::Bmff(s) => s.config_offsets().any(|o| o == offset),
            Source::Ts(_) | Source::Es(_) => false,
        }
    }

    /// Le même accès, ses AU relues par `reader` (lecteur des passes de fond) : voir le module.
    pub(crate) fn background(mut self, reader: Arc<dyn ReadAt>) -> SyntaxAccess {
        self.bytes = Bytes::Background(reader);
        self
    }

    /// [`Self::background`] pour la passe de contrôle qui lit par `reader`.
    pub(crate) fn checked(mut self, reader: &Arc<PassReader>) -> SyntaxAccess {
        self.pass = Some(Arc::clone(reader));
        self.background(Arc::clone(reader) as Arc<dyn ReadAt>)
    }

    /// Échec `e` d'une lecture de fond de `[from, to)` : dans un segment perdu par la passe, l'entrée
    /// est seulement illisible (`InvalidData`).
    fn unread(&self, e: IoError, range: (u64, u64)) -> AuReadError {
        io_read_error(match &self.pass {
            None => e,
            Some(p) => p
                .absorb(e, range)
                .map_or_else(|e| e, |_| IoError::InvalidData(SEGMENT_UNREACHABLE)),
        })
    }

    /// Codec de la piste (celui de sa 1re partie si un nouvel init en change :
    /// [`Self::codec_at`]).
    #[must_use]
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Codec de l'image `decode_idx`.
    #[must_use]
    pub fn codec_at(&self, decode_idx: u32) -> Codec {
        self.source.au().codec_at(decode_idx)
    }

    /// 1re image de la suite d'images de même codec qui contient `decode_idx`.
    fn codec_start(&self, decode_idx: u32) -> u32 {
        match &self.source {
            Source::Bmff(s) => s.index().codec_start(s.track(), decode_idx),
            Source::Ts(_) | Source::Es(_) => 0,
        }
    }

    /// Voie de la base où se lit la position des entrées.
    fn info_lane(&self) -> ReadLane {
        match self.bytes {
            Bytes::Nav => ReadLane::Nav,
            Bytes::Background(_) => ReadLane::Analysis,
        }
    }

    /// Voie de la base où se lisent les jeux de paramètres des séquences.
    fn sets_lane(&self) -> ReadLane {
        match self.bytes {
            Bytes::Nav => ReadLane::Query,
            Bytes::Background(_) => ReadLane::Analysis,
        }
    }

    /// Entrée `decode_idx` de l'index ; `None` : pas publiée.
    pub(crate) fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.source.au().entry(decode_idx)
    }

    /// Lectures du cache de blocs de la navigation du fichier (partagé par toutes ses sources) ;
    /// sert aux tests (un accès de fond n'y lit jamais).
    #[doc(hidden)]
    #[must_use]
    pub fn nav_io_stats(&self) -> IoStats {
        match &self.source {
            Source::Ts(s) => s.io_stats(),
            Source::Es(s) => s.io_stats(),
            Source::Bmff(s) => s.io_stats(),
        }
    }

    /// Entrée `decode_idx`, publiée et dont les lignes sont validées.
    fn committed_entry(&self, decode_idx: u32) -> Result<FrameEntry, SyntaxError> {
        let entry = self
            .source
            .au()
            .entry(decode_idx)
            .ok_or(SyntaxError::UnknownFrame)?;
        if decode_idx >= self.store.committed_frames(self.track) {
            return Err(SyntaxError::NotCommitted);
        }
        Ok(entry)
    }

    /// Détail de l'entrée `at` : lu en base (voie de la navigation, voie des analyses pour un
    /// accès de fond) à la 1re demande de la requête, ensuite gardé dans `at`.
    fn place<'p>(&self, at: &'p mut Place) -> Result<&'p Placed, PlaceError> {
        if let Some(placed) = at.placed.take() {
            return Ok(at.placed.insert(placed));
        }
        let lane = self.info_lane();
        let placed = match &self.source {
            Source::Ts(s) => s
                .index()
                .au_on(lane, s.pid(), at.decode_idx)
                .map(|a| a.map(Placed::Ts)),
            Source::Es(s) => s
                .index()
                .au_on(lane, at.decode_idx)
                .map(|a| a.map(Placed::Es)),
            Source::Bmff(s) => s
                .index()
                .sample_on(lane, s.track(), at.decode_idx)
                .map(|a| a.map(Placed::Bmff)),
        }
        .map_err(PlaceError::Store)?
        .ok_or(PlaceError::OutOfIndex)?;
        Ok(at.placed.insert(placed))
    }

    /// Jeux de l'entrée `at` (lus sur la voie `lane`), séparés par position ([`split_own`] ; le
    /// détail de l'entrée n'est lu que si elle porte des jeux) ; `cancel` est consulté après la
    /// lecture en base.
    fn sets(
        &self,
        lane: ReadLane,
        at: &mut Place,
        cancel: &dyn Fn() -> bool,
    ) -> Result<EntrySets, SyntaxError> {
        let mut sets = self.store.param_sets_for(lane, self.track, at.decode_idx)?;
        // Jeux d'avant un changement de codec : ceux de l'autre codec, jamais en vigueur.
        let start = self.codec_start(at.decode_idx);
        if start > 0 {
            sets.before.retain(|r| r.decode_idx >= start);
        }
        if cancel() {
            return Err(SyntaxError::Cancelled);
        }
        if sets.own.is_empty() {
            return Ok(EntrySets {
                before_known: !sets.truncated,
                sets,
            });
        }
        let start = self.place(at)?.start();
        Ok(split_own(sets, Some(start)))
    }

    /// Syntaxe de l'image `decode_idx` : octets de l'entrée, jeux en vigueur, unités. `cancel`
    /// est consulté avant la lecture.
    ///
    /// # Errors
    /// `UnknownFrame` (image non publiée), `NotCommitted` (lignes pas encore validées),
    /// `StartLost` (image perdue sans octet), `Cancelled`, `Read` (lecture de l'AU), `Store`.
    pub fn frame(
        &self,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FrameSyntax, SyntaxError> {
        self.frame_on(ReadLane::Query, decode_idx, cancel)
    }

    /// [`SyntaxAccess::frame`], les jeux de paramètres lus sur la voie `lane` de la base (export
    /// d'une vue : [`ReadLane::Analysis`], jamais derrière une requête de l'écran). L'entrée et
    /// ses octets se lisent comme pour `frame` (source de la piste).
    ///
    /// # Errors
    /// Celles de [`SyntaxAccess::frame`].
    pub fn frame_on(
        &self,
        lane: ReadLane,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FrameSyntax, SyntaxError> {
        let entry = self.committed_entry(decode_idx)?;
        if cancel() {
            return Err(SyntaxError::Cancelled);
        }
        let mut at = Place::new(decode_idx);
        let placed = self.place(&mut at)?;
        if placed.empty() {
            return Err(SyntaxError::StartLost);
        }
        let damaged = placed.damaged();
        let mut au = Vec::new();
        let inserted = self.read_entry(&mut at, &mut au)?;
        let sets = self.sets(lane, &mut at, cancel)?.sets;
        let codec = self.codec_at(decode_idx);
        let mut syntax = au_syntax(codec, &au, &stored(&sets.before), &stored(&sets.own));
        if sets.truncated {
            // Jeux en vigueur à la fin de l'entrée inconnus : aucun montré, entrée non
            // interprétable (jamais un jeu périmé sans le dire).
            syntax.active.clear();
            syntax.interpretable = false;
        }
        Ok(FrameSyntax {
            entry,
            damaged,
            au,
            syntax,
            inserted: inserted
                .and_then(|r| Some(u32::try_from(r.start).ok()?..u32::try_from(r.end).ok()?)),
        })
    }

    /// AU lues par cet accès depuis sa création (arbres, données, parcours de POC, sonde de la
    /// fréquence d'images) ; sert aux tests.
    #[doc(hidden)]
    #[must_use]
    pub fn au_reads(&self) -> u64 {
        self.reads.load(Ordering::Relaxed)
    }

    /// Octets de l'entrée `decode_idx`, lus comme ceux des arbres de cet accès (source de la
    /// piste, ou lecteur des passes de fond pour un accès de fond) : AU qui porte un jeu actif.
    ///
    /// # Errors
    /// Celles de la lecture de l'AU.
    pub fn au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read_au(decode_idx, buf)
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read_entry(&mut Place::new(decode_idx), buf)
            .map(|_| ())
    }

    /// Octets de l'entrée `at` (son détail lu au plus une fois pour la requête) : par la source
    /// de la piste, ou par le lecteur des passes de fond. Rend la plage des octets insérés
    /// (MP4 : jeux de l'entrée d'échantillon).
    fn read_entry(
        &self,
        at: &mut Place,
        buf: &mut Vec<u8>,
    ) -> Result<Option<std::ops::Range<usize>>, AuReadError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let placed = self.place(at)?;
        match (&self.bytes, &self.source, placed) {
            (Bytes::Nav, Source::Ts(s), Placed::Ts(au)) => s.read_au_at(au, buf).map(|()| None),
            (Bytes::Nav, Source::Es(s), Placed::Es(au)) => s.read_au_at(au, buf).map(|()| None),
            (Bytes::Nav, Source::Bmff(s), Placed::Bmff(sample)) => s.read_sample_at(sample, buf),
            (Bytes::Background(reader), _, _) => self.read_background(&**reader, placed, buf),
            _ => unreachable!("détail lu sur la source de la piste"),
        }
    }

    /// Revalide l'identité du fichier de la piste (un `stat`, sans lecture) et retient le
    /// constat dans l'état partagé par les sources du fichier : à appeler une fois au début d'un
    /// accès de fond (export d'une vue), sur son fil de travail. Une troncature n'est pas une
    /// erreur ici : elle borne les entrées servies ensuite.
    ///
    /// # Errors
    /// `Modified`, ou l'erreur du système (métadonnées illisibles).
    pub fn check_file(&self) -> Result<(), AuReadError> {
        match &self.source {
            Source::Ts(s) => s.check_file(),
            Source::Es(s) => s.check_file(),
            Source::Bmff(s) => s.check_file(),
        }
        .map_err(io_read_error)
    }

    /// Lecture d'un accès de fond : position de l'entrée (`placed`, lue sur la voie des analyses),
    /// octets par `reader` comme la source les lit (TS : `ma_ts::read_es` ; ES brut : l'entrée
    /// entière, bornée à `MAX_AU_BYTES`). L'entrée est d'abord soumise à l'état constaté du
    /// fichier, partagé par les sources du fichier (TS et ES brut) : vu modifié ⇒ `Modified`,
    /// entrée au-delà d'une troncature connue ⇒ `Truncated`, sans lecture. Une lecture en échec
    /// revalide le fichier (un `stat`) puis consulte de nouveau cet état : un fichier modifié rend
    /// `Modified`, et non l'erreur de lecture qu'il a causée. Une lecture qui réussit ne revalide
    /// rien (pas de contrôle toutes les `REVALIDATE_EVERY` lectures comme la source) : une
    /// modification que rien n'a constatée, sans échec de lecture, n'est vue que par
    /// [`SyntaxAccess::check_file`] au début de l'accès.
    fn read_background(
        &self,
        reader: &dyn ReadAt,
        placed: &Placed,
        buf: &mut Vec<u8>,
    ) -> Result<Option<std::ops::Range<usize>>, AuReadError> {
        let never = AtomicBool::new(false);
        let stop = self.pass.as_ref().map_or(&never, |p| p.stop());
        match (&self.source, placed) {
            (Source::Bmff(s), Placed::Bmff(sample)) => s
                .read_background((reader, stop), sample, buf)
                .map_err(|e| self.unread(e, (sample.offset, sample.end()))),
            (Source::Ts(s), Placed::Ts(au)) => {
                s.check_au(au).map_err(io_read_error)?;
                s.index()
                    .read_es(reader, s.pid(), au, buf)
                    .or_else(|e| {
                        buf.clear();
                        s.check_file_until(stop)?;
                        s.check_au(au)?;
                        Err(e)
                    })
                    .map(|()| None)
                    .map_err(|e| self.unread(e, ts_range(au)))
            }
            (Source::Es(s), Placed::Es(au)) => {
                s.check_au(au).map_err(io_read_error)?;
                let size = usize::try_from(au.end.saturating_sub(au.start)).unwrap_or(usize::MAX);
                if size > MAX_AU_BYTES {
                    return Err(io_read_error(IoError::InvalidData(AU_TOO_LARGE)));
                }
                buf.clear();
                buf.resize(size, 0);
                read_full(reader, au.start, buf)
                    .or_else(|e| {
                        buf.clear();
                        s.check_file_until(stop)?;
                        s.check_au(au)?;
                        Err(e)
                    })
                    .map(|()| None)
                    .map_err(io_read_error)
            }
            _ => unreachable!("détail lu sur la source de la piste"),
        }
    }

    /// Données de l'image `decode_idx` : [`ma_es::au_data`] sous les jeux de l'entrée, POC
    /// calculé depuis le point de reprise (voir le module ; `cancel` y est consulté). Les octets
    /// de l'entrée sont lus une fois, pour les données et pour le POC.
    ///
    /// # Errors
    /// `UnknownFrame` (image non publiée), `NotCommitted` (lignes pas encore validées),
    /// `Cancelled` (le parcours gardé reste celui d'avant l'appel), `Read` (lecture d'une AU),
    /// `Store`.
    pub fn data(
        &self,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FrameData, SyntaxError> {
        self.data_on(ReadLane::Query, decode_idx, cancel)
    }

    /// [`SyntaxAccess::data`], les jeux de paramètres (de l'entrée et du parcours de POC) lus sur
    /// la voie `lane` de la base (export d'une vue : [`ReadLane::Analysis`]).
    ///
    /// # Errors
    /// Celles de [`SyntaxAccess::data`].
    pub fn data_on(
        &self,
        lane: ReadLane,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FrameData, SyntaxError> {
        let entry = self.committed_entry(decode_idx)?;
        let mut at = Place::new(decode_idx);
        let placed = self.place(&mut at)?;
        if placed.empty() {
            return Err(SyntaxError::StartLost);
        }
        let undated = matches!(placed, Placed::Ts(a) if a.pts_source == StampSource::Unknown);
        let mut au = Vec::new();
        self.read_entry(&mut at, &mut au)?;
        let own = self.sets(lane, &mut at, cancel)?;
        let sets = &own.sets;
        let AuData {
            mut seq,
            mut pic,
            mut grids,
            mut tiles,
            ..
        } = au_data(
            self.codec_at(decode_idx),
            &au,
            &stored(&sets.before),
            &stored(&sets.own),
        );
        if entry.start_lost {
            // Aucun début de tranche lu : le type rendu n'est que la valeur par défaut.
            pic.picture = PictureType::Unknown;
        }
        let poc = if own.before_known {
            self.poc(lane, decode_idx, &au, &own, cancel)?
        } else {
            // Jeux d'avant la 1re unité inconnus (voir le module) : ni séquence, ni grilles, ni
            // POC.
            (seq, tiles) = (None, None);
            grids.clear();
            None
        };
        Ok(FrameData {
            entry,
            undated,
            size: u32::try_from(au.len()).unwrap_or(u32::MAX),
            poc,
            pic,
            seq,
            grids,
            tiles,
        })
    }

    /// Parcours gardé, sous son verrou. Un autre appel peut le tenir pendant la lecture de
    /// [`MAX_POC_WALK`] entrées : l'attente consulte `cancel` toutes les [`WALK_LOCK_POLL`] et
    /// rend `Cancelled` sans attendre la fin de ce parcours. Un parcours interrompu par une
    /// panique (verrou empoisonné) n'est pas fiable : il est oublié.
    ///
    /// Sondage plutôt qu'attente sur condvar : `cancel` est une fonction sans notification,
    /// qu'une condvar devrait de toute façon relire à échéance courte ; elle n'apporterait que
    /// le réveil immédiat au relâchement (ici au plus [`WALK_LOCK_POLL`] plus tard, devant un
    /// parcours de quelques millisecondes à quelques centaines), au prix d'un garde maison
    /// (drapeau occupé, réveil au `Drop`, y compris en panique, pour garder l'empoisonnement).
    /// L'équité n'y gagnerait pas : `std::sync::Condvar` ne la garantit pas non plus. La
    /// contention est rare (deux demandes de syntaxe simultanées qui parcourent), et chaque
    /// appel retrouve le parcours gardé par le précédent.
    fn walk_lock(
        &self,
        cancel: &dyn Fn() -> bool,
    ) -> Result<MutexGuard<'_, Option<Walk>>, SyntaxError> {
        loop {
            match self.walk.try_lock() {
                Ok(g) => return Ok(g),
                Err(TryLockError::Poisoned(poisoned)) => {
                    let mut g = poisoned.into_inner();
                    *g = None;
                    return Ok(g);
                }
                Err(TryLockError::WouldBlock) => {
                    if cancel() {
                        return Err(SyntaxError::Cancelled);
                    }
                    std::thread::sleep(WALK_LOCK_POLL);
                }
            }
        }
    }

    /// POC de l'entrée `decode_idx` (validée), dont `au` sont les octets et `own` les jeux.
    fn poc(
        &self,
        lane: ReadLane,
        decode_idx: u32,
        au: &[u8],
        own: &EntrySets,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<i32>, SyntaxError> {
        let codec = self.codec_at(decode_idx);
        if codec == Codec::Mpeg2 {
            return Ok(None);
        }
        let src = self.source.au();
        // Dernier point de reprise de `range`, parcouru à rebours ; `cancel` avant chaque entrée.
        let last_rap = |range: std::ops::RangeInclusive<u32>| -> Result<Option<u32>, SyntaxError> {
            for i in range.rev() {
                if cancel() {
                    return Err(SyntaxError::Cancelled);
                }
                if src.entry(i).is_some_and(|e| starts_poc(codec, e.rap)) {
                    return Ok(Some(i));
                }
            }
            Ok(None)
        };
        // Le parcours ne remonte pas au-delà d'un changement de codec.
        let first = self.codec_start(decode_idx);
        let mut walk = self.walk_lock(cancel)?;
        // Point de reprise du parcours gardé, s'il couvre encore l'image : seules les entrées
        // qui le suivent sont à examiner (un point de reprise plus récent l'emporte).
        let kept = walk
            .as_ref()
            .map(|w| w.start)
            .filter(|&s| (first..=decode_idx).contains(&s) && decode_idx - s < MAX_POC_WALK);
        let start = if let Some(s) = kept {
            last_rap(s + 1..=decode_idx)?.unwrap_or(s)
        } else {
            let lowest = decode_idx.saturating_sub(MAX_POC_WALK - 1).max(first);
            match last_rap(lowest..=decode_idx)? {
                Some(r) => r,
                None if lowest == first => first,
                None => return Ok(None),
            }
        };
        // Parcours gardé repris sur une copie : une annulation le laisse tel quel.
        let mut cur = walk
            .as_ref()
            .filter(|w| w.start == start && w.pos.is_none_or(|p| p <= decode_idx))
            .cloned();
        if let Some(w) = &cur
            && w.pos == Some(decode_idx)
        {
            return Ok(w.poc);
        }
        let from = cur.as_ref().and_then(|w| w.pos).map_or(start, |p| p + 1);
        let mut buf = Vec::new();
        for i in from..=decode_idx {
            let mut at = Place::new(i);
            let bytes: &[u8] = if i == decode_idx {
                au
            } else {
                if cancel() {
                    return Err(SyntaxError::Cancelled);
                }
                self.read_entry(&mut at, &mut buf)?;
                &buf
            };
            if cur.is_none() {
                // Point de reprise : jeux en vigueur avant sa 1re unité (D10 de M5) ; ceux de
                // l'entrée demandée sont déjà lus.
                let read;
                let rap = if i == decode_idx {
                    own
                } else {
                    read = self.sets(lane, &mut at, cancel)?;
                    &read
                };
                if !rap.before_known {
                    // Jeux d'avant le point de reprise incomplets : pas de parcours (le gardé
                    // reste).
                    return Ok(None);
                }
                cur = Some(Walk {
                    start,
                    pos: None,
                    poc: None,
                    walker: PocWalker::new(codec, &stored(&rap.sets.before)),
                });
            }
            let Some(w) = cur.as_mut() else {
                unreachable!("parcours créé ci-dessus")
            };
            w.poc = w.walker.next(bytes);
            w.pos = Some(i);
        }
        let poc = cur.as_ref().and_then(|w| w.poc);
        *walk = cur;
        Ok(poc)
    }

    /// Cadence des images codées (une par entrée ; HEVC en trames : celle des trames, pas des images
    /// affichées) de la 1re séquence lisible parmi les premières entrées **validées**
    /// (D10 : jamais sur des jeux incomplets). Fixée dès qu'une séquence est lue (avec ou sans
    /// fréquence) ou que [`STATS_PROBE`] entrées sont sondées sans séquence ; sinon à rechercher
    /// à l'appel suivant (entrées validées encore trop peu nombreuses). Une piste de moins de
    /// [`STATS_PROBE`] entrées sans séquence lisible est donc sondée à chaque appel, sur au plus
    /// `STATS_PROBE − 1` entrées.
    fn frame_rate(&self, frames: u32) -> Result<Rate, SyntaxError> {
        let probe = frames
            .min(STATS_PROBE)
            .min(self.store.committed_frames(self.track));
        let mut au = Vec::new();
        for i in 0..probe {
            let mut at = Place::new(i);
            self.read_entry(&mut at, &mut au)?;
            let EntrySets { sets, before_known } =
                self.sets(ReadLane::Query, &mut at, &|| false)?;
            if !before_known {
                continue;
            }
            let data = au_data(
                self.codec_at(i),
                &au,
                &stored(&sets.before),
                &stored(&sets.own),
            );
            if data.seq.is_some() {
                return Ok(Rate::Fixed(data.picture_rate));
            }
        }
        Ok(if probe == STATS_PROBE {
            Rate::Fixed(None)
        } else {
            Rate::Unknown
        })
    }

    /// Nombre d'images, durée et débit moyen de la piste (entrées publiées), en temps constant :
    /// nombre d'entrées et octets d'ES lus sous le même verrou de l'index, qui tient leur total.
    /// Seule la fréquence d'images est cherchée, dans au plus 16 entrées validées, jusqu'à ce
    /// qu'elle soit fixée (voir `frame_rate`) ; avant, la durée d'un ES brut est absente. Durée :
    /// TS, dernier PTS de l'index − premier (hors images au PTS inconnu) + une durée d'image (de la
    /// fréquence d'images, sinon l'écart moyen) ; ES brut, `frames` / cadence des images codées.
    ///
    /// # Errors
    /// `Read` (lecture d'une AU), `Store`.
    pub fn stats(&self) -> Result<SeqStats, SyntaxError> {
        let src = self.source.au();
        let (frames, bytes, start_lost) = self.source.published_bytes();
        // Sonde hors du verrou (jusqu'à 16 AU et 16 lectures en base) : deux appels concurrents
        // peuvent sonder tous deux, aucun n'attend l'autre ; la 1re valeur fixée reste.
        let known = *lock(&self.rate);
        let rate = match known {
            Rate::Fixed(r) => r,
            Rate::Unknown => {
                let found = self.frame_rate(frames)?;
                let mut rate = lock(&self.rate);
                if let Rate::Unknown = *rate {
                    *rate = found;
                }
                match *rate {
                    Rate::Fixed(r) => r,
                    Rate::Unknown => None,
                }
            }
        };
        let hz = u128::from(PTS_HZ);
        let tick = |n: u32| {
            rate.and_then(|r| {
                let t = u128::from(n) * hz * u128::from(r.den) / u128::from(r.num);
                i64::try_from(t).ok()
            })
        };
        let duration = match src.pts_order() {
            _ if frames == 0 => None,
            PtsOrder::Presentation => {
                let dated = |ranks: &mut dyn Iterator<Item = u32>| {
                    for p in ranks.take(STATS_PROBE as usize) {
                        let Some(e) = src.decode_idx_of(p).and_then(|d| src.entry(d)) else {
                            break;
                        };
                        if !self.source.undated(&e)? {
                            return Ok(Some((p, e.pts)));
                        }
                    }
                    Ok::<_, SyntaxError>(None)
                };
                match (dated(&mut (0..frames))?, dated(&mut (0..frames).rev())?) {
                    (Some((i, first)), Some((j, last))) => {
                        let span = last - first;
                        let one = tick(1).or_else(|| (j > i).then(|| span / i64::from(j - i)));
                        one.map(|f| span + f)
                    }
                    _ => None,
                }
            }
            PtsOrder::Decode => tick(frames),
        };
        let mean_bps = duration.filter(|&d| d > 0).and_then(|d| {
            let bps = u128::from(bytes) * 8 * hz / u128::from(d.unsigned_abs());
            u64::try_from(bps).ok()
        });
        Ok(SeqStats {
            frames,
            duration,
            mean_bps,
            start_lost: Some(start_lost).filter(|&n| n > 0),
        })
    }

    /// Séquences de la piste (SHEET.SEQ.01), sur ses entrées validées : une nouvelle commence à
    /// l'image dont le contenu du SPS actif (et de son VPS en HEVC ; du bloc de séquence en
    /// MPEG-2) diffère de celui de la précédente. Un jeu répété à l'identique ou un PPS qui change
    /// n'en ouvrent pas. Les images d'avant le 1er jeu reçu ne sont d'aucune séquence.
    ///
    /// Les jeux se lisent en base. Des AU ne sont lues que si plusieurs SPS d'identifiants
    /// différents sont en vigueur : le SPS actif est alors celui de la 1re tranche, lue aux images
    /// où un jeu change et aux points d'accès, seuls endroits où un autre SPS peut être activé
    /// (H.264 §7.4.1.2.1, H.265 §7.4.2.4.2). Une image dont la 1re tranche ne dit rien (illisible,
    /// entrée trop grande ou invalide) laisse la main à la suivante, `SEQUENCE_PROBE` au plus.
    ///
    /// Au plus `MAX_SEQUENCES` : au-delà, la dernière absorbe le reste ([`Sequences::truncated`]).
    /// Le résultat est gardé tant qu'aucune entrée n'est validée. `cancel` est consulté à chaque
    /// page de jeux et à chaque image examinée.
    ///
    /// # Errors
    /// `Cancelled`, `Read` (fichier modifié, tronqué ou illisible), `Store`.
    pub fn sequences(&self, cancel: &dyn Fn() -> bool) -> Result<Sequences, SyntaxError> {
        let frames = self.store.committed_frames(self.track);
        if let Some((n, kept)) = &*lock(&self.sequences)
            && *n == frames
        {
            return Ok(kept.clone());
        }
        let mut scan = SequenceScan::new(self.codec);
        // Image dont les jeux sont en cours de réception.
        let mut group: Option<u32> = None;
        let mut after = None;
        'pages: loop {
            if cancel() {
                return Err(SyntaxError::Cancelled);
            }
            let rows =
                self.store
                    .param_sets_all_on(self.sets_lane(), self.track, after, SETS_PAGE)?;
            let last_page = rows.len() < SETS_PAGE as usize;
            for row in rows {
                let at = row.decode_idx;
                if at >= frames {
                    break 'pages;
                }
                if let Some(g) = group.filter(|&g| g != at) {
                    self.settle(&mut scan, g..at, cancel)?;
                    if scan.out.truncated {
                        break 'pages;
                    }
                }
                group = Some(at);
                after = Some(u64::from(row.serial));
                scan.receive(self.codec_at(at), row);
            }
            if last_page {
                break;
            }
        }
        if let Some(g) = group
            && !scan.out.truncated
        {
            self.settle(&mut scan, g..frames, cancel)?;
        }
        let out = scan.finish(frames);
        *lock(&self.sequences) = Some((frames, out.clone()));
        Ok(out)
    }

    /// Séquences ouvertes parmi les images `range`, dont la 1re a reçu les derniers jeux de
    /// `scan` et dont aucune autre n'en reçoit.
    fn settle(
        &self,
        scan: &mut SequenceScan,
        range: std::ops::Range<u32>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), SyntaxError> {
        if let Some(ids) = scan.only() {
            scan.active(range.start, ids);
            return Ok(());
        }
        if !scan.ambiguous() {
            return Ok(());
        }
        let first = range.start;
        let mut probe = 0;
        for i in range {
            if cancel() {
                return Err(SyntaxError::Cancelled);
            }
            if scan.out.truncated {
                break;
            }
            let rap = || {
                let e = self.source.au().entry(i);
                e.is_some_and(|e| e.rap != RapKind::None)
            };
            if i == first || rap() {
                probe = SEQUENCE_PROBE;
            }
            if probe == 0 || self.codec_at(i) != scan.codec {
                continue;
            }
            probe -= 1;
            if let Some(ids) = self.active_ids(i, cancel)? {
                scan.active(i, ids);
                probe = 0;
            }
        }
        Ok(())
    }

    /// Jeux de séquence qu'active la 1re tranche de l'entrée `decode_idx` ; `None` si elle ne le
    /// dit pas.
    fn active_ids(
        &self,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<ActiveIds>, SyntaxError> {
        self.probe(decode_idx, cancel, active_ids)
    }

    /// Ce que `read` tire de l'entrée `decode_idx` : codec, octets, jeux reçus avant elle. `None`
    /// aussi si l'entrée est trop grande ou invalide (les autres restent lisibles), ou si la
    /// position de ses jeux est inconnue.
    fn probe<T>(
        &self,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
        read: impl Fn(Codec, &[u8], &[StoredParam<'_>]) -> Option<T>,
    ) -> Result<Option<T>, SyntaxError> {
        let mut at = Place::new(decode_idx);
        let mut au = Vec::new();
        match self.read_entry(&mut at, &mut au) {
            Ok(_) => {}
            Err(AuReadError::Other {
                kind: std::io::ErrorKind::InvalidData,
                ..
            }) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let own = self.sets(self.sets_lane(), &mut at, cancel)?;
        if !own.before_known {
            return Ok(None);
        }
        let codec = self.codec_at(decode_idx);
        Ok(read(codec, &au, &stored(&own.sets.before)))
    }

    /// Ce que le conteneur dit de l'entrée `decode_idx` : métadonnées HDR et Dolby Vision (PMT en
    /// vigueur à cette entrée, entrée d'échantillon), indicateur d'accès aléatoire de son PES (TS).
    fn declared(&self, decode_idx: u32) -> Result<(ContainerHdr, Option<bool>), SyntaxError> {
        let mut at = Place::new(decode_idx);
        Ok(match (self.place(&mut at), &self.source) {
            (Ok(Placed::Ts(au)), Source::Ts(s)) => {
                let at = au.start.packet_offset;
                let declared = s.index().video_descriptors_between(s.pid(), at, at);
                let hdr = ContainerHdr {
                    dovi: declared.and_then(|d| d.dovi),
                    ..ContainerHdr::default()
                };
                (hdr, au.random_access)
            }
            (Ok(Placed::Bmff(sample)), Source::Bmff(s)) => (s.container_hdr(sample), None),
            (Err(PlaceError::Store(e)), _) => return Err(e.into()),
            _ => (ContainerHdr::default(), None),
        })
    }

    /// Faits de la séquence `seq` (rang dans [`Self::sequences`]), lus à son 1er point d'accès
    /// intact, à défaut à sa 1re image interprétable (`facts_of`) ; `None` si aucune ne
    /// l'est. L'indicateur d'accès aléatoire est celui de cette image. Débit et intervalles mesurés :
    /// absents.
    ///
    /// # Errors
    /// `UnknownFrame` (séquence inconnue), `Cancelled`, `Read`, `Store`.
    pub fn facts(
        &self,
        seq: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<VideoFacts>, SyntaxError> {
        let s = self
            .sequences(cancel)?
            .list
            .get(seq as usize)
            .copied()
            .ok_or(SyntaxError::UnknownFrame)?;
        Ok(self.facts_of(&s, cancel)?.any())
    }

    /// Les mêmes faits, ce qu'ils valent, et l'image d'où ils viennent.
    ///
    /// # Errors
    /// Celles de [`SyntaxAccess::facts`].
    pub fn rated_facts(
        &self,
        seq: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<RatedFacts>, SyntaxError> {
        let sequences = self.sequences(cancel)?;
        let s = sequences.list.get(seq as usize).copied();
        let s = s.ok_or(SyntaxError::UnknownFrame)?;
        let ReadFacts {
            read,
            decode_idx,
            damaged,
        } = self.read_facts(&s, cancel)?;
        let mut start_lost = None;
        // Un flux sans perte n'a rien à parcourir.
        if self.source.published_bytes().2 > 0 {
            for i in s.first..=s.last {
                if cancel() {
                    return Err(SyntaxError::Cancelled);
                }
                start_lost = self.lost_since(i)?;
                if start_lost.is_some() {
                    break;
                }
            }
        }
        let (facts, quality) = match read {
            SequenceFacts::Sure(f) if start_lost.is_some() => (f, FactsQuality::Partial),
            SequenceFacts::Sure(f) => (f, FactsQuality::Sure),
            SequenceFacts::Partial(f) => (f, FactsQuality::Partial),
            SequenceFacts::Doubtful(f) => (f, FactsQuality::Doubtful),
            SequenceFacts::Unread => return Ok(None),
        };
        Ok(Some(RatedFacts {
            facts,
            quality,
            decode_idx,
            start_lost,
            damaged,
        }))
    }

    /// Pourquoi l'entrée `i` n'a pas son début ; `None` si elle l'a, ou s'il est avant la capture.
    fn lost_since(&self, i: u32) -> Result<Option<LostWhy>, SyntaxError> {
        if !self.entry(i).is_some_and(|e| e.start_lost) {
            return Ok(None);
        }
        let why = self.place(&mut Place::new(i))?.start_lost();
        Ok(why.filter(|&w| w != LostWhy::CaptureStart))
    }

    /// Faits de la séquence `s`, et ce qu'ils valent ([`SequenceFacts`]).
    ///
    /// Une perte peut couper un jeu de paramètres et recoller ses octets à d'autres : ce jeu, lisible
    /// et faux, ouvre alors une séquence. Dès qu'une image de la séquence est endommagée, un point
    /// d'accès ne compte donc que s'il porte lui-même ses jeux.
    ///
    /// Les SEI qui valent pour toute la séquence (HDR) sont dues à son image de tête (IDR, BLA) ;
    /// les points d'accès suivants n'ont pas à les redire. Une vidéo PQ n'est donc dite sans
    /// métadonnées que si une image de tête intacte n'en porte pas, ou si aucun des points d'accès
    /// essayés, tous intacts, n'en porte. Une perte a pu les emporter.
    ///
    /// Images essayées : les points d'accès intacts, [`SEQUENCE_PROBE`] au plus, puis les
    /// [`SEQUENCE_PROBE`] premières images de la séquence.
    pub(crate) fn facts_of(
        &self,
        s: &Sequence,
        cancel: &dyn Fn() -> bool,
    ) -> Result<SequenceFacts, SyntaxError> {
        Ok(self.read_facts(s, cancel)?.read)
    }

    /// [`Self::facts_of`], et l'image d'où ils viennent (la 1re de la séquence si aucune).
    fn read_facts(
        &self,
        s: &Sequence,
        cancel: &dyn Fn() -> bool,
    ) -> Result<ReadFacts, SyntaxError> {
        let mut other = false;
        let done = |read, decode_idx, damaged| ReadFacts {
            read,
            decode_idx,
            damaged,
        };
        let (mut bare, mut whole, mut tried) = (None, true, 0);
        // Une image endommagée a été vue depuis le début de la séquence.
        let mut torn = false;
        // Première image dont l'état n'est pas lu. Il l'est au point d'accès suivant : chaque état
        // est une requête en base, qu'une séquence sans point d'accès n'a pas à payer.
        let mut unseen = s.first;
        for i in s.first..=s.last {
            if cancel() {
                return Err(SyntaxError::Cancelled);
            }
            let entry = self.entry(i);
            // Un point d'accès perdu n'est plus un point d'accès : il a pu porter les métadonnées.
            whole = whole && self.lost_since(i)?.is_none();
            let rap = entry.map_or(RapKind::None, |e| e.rap);
            if rap == RapKind::None {
                continue;
            }
            while !torn && unseen < i {
                if cancel() {
                    return Err(SyntaxError::Cancelled);
                }
                let mut at = Place::new(unseen);
                let placed = self.place(&mut at)?;
                torn = placed.torn();
                other |= torn && placed.start_lost().is_none();
                unseen += 1;
            }
            unseen = i + 1;
            let damaged = self.place(&mut Place::new(i))?.damaged();
            torn |= damaged;
            other |= damaged;
            let facts = if damaged || (torn && !self.carries_sets(i, cancel)?) {
                None
            } else {
                self.facts_at(i, cancel)?
            };
            match facts {
                Some(f) if f.hdr != Some(HdrNature::Pq) => {
                    return Ok(done(SequenceFacts::Sure(f), i, other));
                }
                Some(f) if whole && matches!(rap, RapKind::Idr | RapKind::Bla) => {
                    return Ok(done(SequenceFacts::Sure(f), i, other));
                }
                Some(f) => {
                    bare.get_or_insert((f, i));
                }
                None => {
                    whole = false;
                    other |= !torn;
                }
            }
            tried += 1;
            if tried == SEQUENCE_PROBE {
                break;
            }
        }
        if let Some((f, i)) = bare {
            let read = if whole {
                SequenceFacts::Sure(f)
            } else {
                SequenceFacts::Partial(f)
            };
            return Ok(done(read, i, other));
        }
        torn = false;
        for i in s.first..=s.last.min(s.first.saturating_add(SEQUENCE_PROBE - 1)) {
            if cancel() {
                return Err(SyntaxError::Cancelled);
            }
            let mut at = Place::new(i);
            let placed = self.place(&mut at)?;
            torn |= placed.torn();
            other |= placed.torn() && placed.start_lost().is_none();
            if placed.start_lost().is_some() {
                continue;
            }
            if let Some(f) = self.facts_at(i, cancel)? {
                let read = if torn {
                    SequenceFacts::Doubtful(f)
                } else {
                    SequenceFacts::Partial(f)
                };
                return Ok(done(read, i, other));
            }
        }
        Ok(done(SequenceFacts::Unread, s.first, other))
    }

    /// L'image `decode_idx` porte ses jeux de paramètres ([`has_sets`]).
    fn carries_sets(
        &self,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<bool, SyntaxError> {
        let read = |codec, au: &[u8], _: &[StoredParam<'_>]| has_sets(codec, au).then_some(());
        Ok(self.probe(decode_idx, cancel, read)?.is_some())
    }

    /// Faits lus à l'image `decode_idx` ; `None` si elle n'est pas interprétable.
    fn facts_at(
        &self,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<VideoFacts>, SyntaxError> {
        let (container, random_access) = self.declared(decode_idx)?;
        let facts = self.probe(decode_idx, cancel, |codec, au, before| {
            video_facts(codec, before, au, &container)
        })?;
        Ok(facts.map(|mut f| {
            f.random_access = random_access;
            f
        }))
    }

    /// Taille d'affichage (largeur, hauteur) de la séquence de l'entrée `decode_idx`, d'après les
    /// jeux en vigueur à la fin de l'entrée ; `None` si l'image n'est pas interprétable. Gardée
    /// par `serial` du SPS (MPEG-2 : du bloc de séquence) quand un seul identifiant est en
    /// vigueur : une entrée de la même séquence est rendue sans lire son AU. Le cache n'a qu'une
    /// place (la dernière séquence lue) : plusieurs identifiants en vigueur, ou une autre
    /// séquence, font relire l'AU. Les jeux se lisent sur la voie « requêtes », sans annulation
    /// (une requête de jeux et une AU au plus).
    ///
    /// # Errors
    /// `UnknownFrame` (image non publiée), `NotCommitted` (lignes pas encore validées), `Read`
    /// (lecture de l'AU), `Store`.
    pub fn seq_size(&self, decode_idx: u32) -> Result<Option<(u32, u32)>, SyntaxError> {
        self.committed_entry(decode_idx)?;
        let mut at = Place::new(decode_idx);
        let EntrySets { sets, before_known } = self.sets(ReadLane::Query, &mut at, &|| false)?;
        if !before_known {
            return Ok(None);
        }
        // Lignes coupées : le dernier jeu de séquence de l'entrée n'est pas connu, la taille
        // n'est pas gardée (elle se lit dans les octets de l'entrée).
        let codec = self.codec_at(decode_idx);
        let key = seq_key(codec, &sets).filter(|_| !sets.truncated);
        if let Some(k) = key
            && let Some((kept, size)) = *lock(&self.size)
            && kept == k
        {
            return Ok(Some(size));
        }
        let mut au = Vec::new();
        self.read_entry(&mut at, &mut au)?;
        let size = au_data(codec, &au, &stored(&sets.before), &stored(&sets.own))
            .seq
            .map(|s| (s.width, s.height));
        if let (Some(k), Some(size)) = (key, size) {
            *lock(&self.size) = Some((k, size));
        }
        Ok(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(serial: u32, offset: u64, bytes: &[u8]) -> ParamSetRow {
        ParamSetRow {
            track: 0,
            serial,
            kind: ParamKind::Pps,
            id: 0,
            dep: None,
            decode_idx: 1,
            offset,
            bytes: bytes.to_vec(),
        }
    }

    fn serials(rows: &[ParamSetRow]) -> Vec<u32> {
        rows.iter().map(|r| r.serial).collect()
    }

    /// Un point de reprise HEVC ne remet pas le POC à zéro.
    #[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
    #[test]
    fn poc_walk_never_starts_at_an_hevc_recovery_point() {
        let recovery = RapKind::Recovery {
            pres_span: 0,
            broken_link: false,
            exact: true,
        };
        assert!(starts_poc(Codec::H264, recovery));
        assert!(!starts_poc(Codec::Hevc, recovery));
        assert!(starts_poc(Codec::Hevc, RapKind::Cra));
        assert!(!starts_poc(Codec::Hevc, RapKind::None));
    }

    /// Lignes coupées : les jeux d'avant la 1re unité sont connus si une ligne gardée est située
    /// dans l'entrée (les lignes coupées la suivent dans le flux), inconnus si toutes les lignes
    /// gardées la précèdent ou si la position de l'entrée est inconnue.
    #[test]
    fn cut_rows_hide_the_sets_before_the_entry_only_without_a_kept_row_inside() {
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let cut = |own: Vec<ParamSetRow>, truncated| ParamSetsFor {
            before: vec![row(0, 10, &pps)],
            own,
            truncated,
        };
        let inside = vec![row(1, 600, &pps), row(2, 1_000, &pps)];
        let outside = vec![row(1, 600, &pps), row(2, 900, &pps)];
        let known = |sets, start| split_own(sets, start).before_known;
        assert!(known(cut(inside.clone(), true), Some(1_000)));
        assert!(!known(cut(outside.clone(), true), Some(1_000)));
        assert!(!known(cut(inside.clone(), true), None));
        assert!(known(cut(outside, false), Some(1_000)));
        assert!(known(cut(inside, false), None));
    }

    /// `es_h264` indexé et l'accès à sa syntaxe (le fichier garde l'index).
    fn es_h264() -> (crate::EsFile, Arc<SyntaxAccess>) {
        let path = ma_testkit::corpus_file("es_h264");
        let store = Arc::new(ma_store::Workspace::temporary().unwrap())
            .create_store(ma_store::StoreOptions::default())
            .unwrap();
        let mut f = crate::EsFile::start_with_syntax(
            ma_io::Source::File(ma_io::FileSource::open(&path).unwrap()),
            Codec::H264,
            store,
            ma_es::SyntaxLevel::Full,
        );
        f.join().unwrap();
        let syn = Arc::new(f.syntax());
        (f, syn)
    }

    /// L'attente du verrou du parcours de POC consulte l'annulation : une demande annulée
    /// pendant qu'un autre appel tient le parcours (lecture de 4 096 entrées au plus) rend
    /// `Cancelled` sans attendre qu'il le lâche.
    #[test]
    fn waiting_for_the_poc_walk_is_cancellable() {
        let (_f, syn) = es_h264();
        let held = syn.walk.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let waiter = Arc::clone(&syn);
        let t = std::thread::spawn(move || {
            // 1er appel : après la lecture des jeux de l'entrée ; ensuite, annulée.
            let calls = std::cell::Cell::new(0u32);
            let r = waiter.data(5, &|| {
                calls.set(calls.get() + 1);
                calls.get() > 1
            });
            let _ = tx.send(matches!(r, Err(SyntaxError::Cancelled)));
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10));
        drop(held);
        t.join().unwrap();
        assert_eq!(got, Ok(true), "attente du verrou du parcours non annulée");
        // Le verrou relâché, la demande aboutit.
        assert!(syn.data(5, &|| false).unwrap().poc.is_some());
    }

    /// Lecteur de fond dont la 1re lecture est retenue jusqu'à un signal (son entrée est
    /// annoncée) ; les suivantes lisent aussitôt.
    struct FirstReadHeld {
        inner: Arc<dyn ReadAt>,
        entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
        release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    }

    impl ReadAt for FirstReadHeld {
        fn len(&self) -> u64 {
            self.inner.len()
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            let release = lock(&self.release).take();
            if let Some(release) = release {
                if let Some(entered) = lock(&self.entered).take() {
                    let _ = entered.send(());
                }
                let _ = release.recv_timeout(std::time::Duration::from_secs(60));
            }
            self.inner.read_at(offset, buf)
        }
    }

    /// La sonde de la fréquence d'images de `stats` ne tient pas le verrou de la fréquence : un
    /// 2e appel pendant une sonde retenue (lecture bloquée) sonde à son tour et répond, sans
    /// attendre la 1re.
    #[test]
    fn frame_rate_probe_does_not_block_other_stats() {
        let (f, _) = es_h264();
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let reader = Arc::new(FirstReadHeld {
            inner: f.reader(),
            entered: Mutex::new(Some(entered_tx)),
            release: Mutex::new(Some(release_rx)),
        });
        let syn = Arc::new(f.syntax().background(reader));
        let first = Arc::clone(&syn);
        let a = std::thread::spawn(move || first.stats().map(|s| s.duration));
        entered
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("sonde jamais commencée");
        let (tx, rx) = std::sync::mpsc::channel();
        let second = Arc::clone(&syn);
        let b = std::thread::spawn(move || {
            let _ = tx.send(second.stats().map(|s| s.duration).ok());
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10));
        release.send(()).unwrap();
        let first = a.join().unwrap().unwrap();
        b.join().unwrap();
        let got = got.expect("2e appel bloqué derrière la sonde du 1er");
        assert!(got.is_some_and(|d| d.is_some()), "{got:?}");
        assert_eq!(got, Some(first));
    }

    /// Un parcours de POC dont le verrou est empoisonné (panique d'un appelant qui le tenait)
    /// n'est pas repris : il est oublié et refait. Ici, le parcours laissé par la panique porte
    /// un faux POC pour l'image demandée ; il ne doit pas être rendu.
    #[test]
    fn poisoned_poc_walk_is_forgotten() {
        let (_f, syn) = es_h264();
        let n = 5;
        let want = syn.data(n, &|| false).unwrap().poc;
        assert!(want.is_some());
        let start = syn.walk.lock().unwrap().as_ref().map(|w| w.start).unwrap();
        let poisoner = Arc::clone(&syn);
        let r = std::thread::spawn(move || {
            let mut g = poisoner.walk.lock().unwrap();
            *g = Some(Walk {
                start,
                pos: Some(n),
                poc: Some(12_345),
                walker: PocWalker::new(Codec::H264, &[]),
            });
            panic!("parcours interrompu");
        })
        .join();
        assert!(r.is_err());
        assert!(syn.walk.is_poisoned());
        assert_eq!(syn.data(n, &|| false).unwrap().poc, want);
    }

    #[test]
    fn own_rows_are_split_by_position_never_by_bytes() {
        // Entrée commençant à l'octet 1 000. (a) PPS avant l'entrée, aux mêmes octets que celui
        // qu'elle répète : `before`. (b) Unité réduite à son en-tête dans l'entrée : `own`.
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let sets = ParamSetsFor {
            before: vec![row(0, 10, &pps)],
            own: vec![
                row(1, 600, &pps),
                row(2, 1_000, &[0x68]),
                row(3, 1_999, &pps),
                row(4, 2_000, &pps),
            ],
            truncated: false,
        };
        let got = split_own(sets.clone(), Some(1_000)).sets;
        assert_eq!(serials(&got.before), [0, 1]);
        assert_eq!(serials(&got.own), [2, 3, 4]);
        // Sans position connue : toutes lues dans l'ordre du flux.
        let got = split_own(sets, None).sets;
        assert_eq!(
            (serials(&got.before), serials(&got.own)),
            (vec![0], vec![1, 2, 3, 4])
        );
    }
}
