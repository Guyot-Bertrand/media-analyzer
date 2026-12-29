//! Navigateur d'images : décodage continu, fenêtres de conversion, cache LRU et tolérance aux AU
//! corrompues.
//!
//! Le `Navigator` sert une image (numéro de présentation, viewport) à la fois. Il poursuit le
//! décodage en cours quand c'est possible (image suivante, saut court en avant), sinon il repart du
//! point d'accès aléatoire donné par [`start_for`]. Pendant le décodage, seules les images d'une
//! fenêtre autour de la cible sont converties ; les autres sont jetées sans conversion.
//!
//! Codec qui change en route ([`AuSource::codec_at`], nouvel init d'une variante) : un décodeur par
//! codec, un seul ouvert à la fois. Le décodeur courant est vidé à la fin de sa partie, comme à la
//! fin du fichier ; une demande dans l'autre partie le remplace et part d'un point d'accès de
//! cette partie. Aucune session, fenêtre ni départ ne franchit le changement.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use ma_es::{ColorTracker, DeclaredColors};

use crate::decoder::EventQueue;
use crate::{
    AuReadError, AuSource, Codec, ColorMatrix, ColorSpec, DecodeError, DecodeErrorKind,
    DecodeEvent, DecodeMode, DecodedFrame, Decoder, DecoderFactory, DecoderStats, FrameEntry,
    ModePref, NotDecodable, PtsOrder, Received, Rect, Size, Viewport, ViewportError, start_for,
};

/// Côté minimal de la sortie du viewport de sondage : le traitement vidéo VA-API (VPP) refuse les
/// sorties de moins de 16 pixels (« Hardware does not support scaling to size 2x2 »), ce qui,
/// avec 2×2, faisait repasser en logiciel dès le sondage. Le décodeur borne le viewport à la
/// taille de l'image si elle est plus petite.
const PROBE_SIDE: u32 = 16;

/// Viewport minimal utilisé pour apprendre la taille de l'image.
const PROBE_VIEWPORT: Viewport = Viewport {
    region: Rect {
        x: 0,
        y: 0,
        w: PROBE_SIDE,
        h: PROBE_SIDE,
    },
    out: Size {
        w: PROBE_SIDE,
        h: PROBE_SIDE,
    },
};

/// Réglages du navigateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavConfig {
    /// Capacité du cache, en images.
    pub cache_frames: usize,
    /// Marge de réordonnancement : on poursuit le décodage tant que la prochaine AU ne dépasse pas
    /// la cible de plus de `reorder_margin + latency`.
    pub reorder_margin: u32,
    /// Images converties après la cible.
    ///
    /// Ne s'applique qu'aux images qui sortent du décodeur pendant l'appel (vidage compris) : le
    /// navigateur s'arrête dès la cible obtenue, pour un pas aussi court que possible. Le
    /// préchargement des images suivantes relève de `FrameService` (Tâche 6).
    pub keep_ahead: u32,
    /// Images converties avant la cible, pour une demande en arrière (image précédente de la
    /// dernière demande de premier plan, ou préchargement [`Direction::Backward`]).
    pub keep_behind: u32,
}

impl Default for NavConfig {
    fn default() -> Self {
        NavConfig {
            cache_frames: 48,
            reorder_margin: 16,
            keep_ahead: 16,
            keep_behind: 24,
        }
    }
}

/// Échec d'une demande d'image.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("image {pres_idx} hors du fichier ({len} images)")]
    OutOfRange { pres_idx: u32, len: u32 },
    #[error("image {pres_idx} indécodable : {reason}")]
    NotDecodable { pres_idx: u32, reason: NotDecodable },
    #[error("demande préemptée")]
    Preempted,
    /// Lecture de l'AU en échec : fichier tronqué ou modifié, base supprimée, autre erreur.
    #[error("lecture de la source : {0}")]
    Io(AuReadError),
    #[error(transparent)]
    Decoder(DecodeError),
    #[error("viewport invalide : {0}")]
    Viewport(ViewportError),
    /// Deux AU envoyées au décodeur portent le PTS de l'image demandée : l'image sortie sous ce
    /// PTS ne peut pas être attribuée (index qui viole l'unicité des PTS, R20).
    #[error("image {pres_idx} : PTS {pts} porté par plusieurs AU, image non identifiable")]
    DuplicatePts { pres_idx: u32, pts: i64 },
    /// Ordre de décodage ([`PtsOrder::Decode`], ES brut) : la clé interne de l'image demandée
    /// est portée par plusieurs AU envoyées (index qui viole son contrat). La clé n'est pas un
    /// horodatage : elle n'est pas affichée.
    #[error(
        "image {pres_idx} : identifiée par plusieurs AU (ordre de décodage), image non identifiable"
    )]
    DuplicateKey { pres_idx: u32 },
}

/// Sens de navigation : choisit la fenêtre d'images converties autour de la cible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Fenêtre `[cible, cible + keep_ahead]`.
    Forward,
    /// Fenêtre `[cible - keep_behind, cible]`.
    Backward,
}

/// Usage d'une demande : il décide des images converties et de leur mise en cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Image de la vue ou préchargement : fenêtre du sens donné, images converties mises en cache.
    View(Direction),
    /// Demande « proche » (vignette) : seule la cible est convertie, et rien n'entre dans le
    /// cache (les vignettes ont leur propre cache chez l'appelant et ne doivent pas évincer les
    /// images préchargées de la vue).
    Near,
}

/// Images à convertir pendant un décodage : `pts` → image, viewport, et mise en cache.
struct Wanted {
    frames: HashMap<i64, u32>,
    vp: Viewport,
    cache: bool,
}

/// Plus grand nombre de RAP essayés par [`Navigator::probe_size`].
const PROBE_ATTEMPTS: usize = 8;

/// Erreurs `InvalidData` consécutives tolérées de `receive` : au-delà, le décodeur est jugé
/// bloqué et l'erreur remonte (garde contre une boucle sans fin).
const MAX_RECEIVE_ERRORS: u32 = 64;

/// Compteurs du navigateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NavStats {
    /// AU envoyées au décodeur.
    pub aus_sent: u64,
    /// Demandes servies par le cache.
    pub cache_hits: u64,
    /// Compteurs du décodeur courant.
    pub decoder: DecoderStats,
    /// Réouvertures en logiciel après un repli silencieux ([`Decoder::silent_software`]) : 0 ou 1.
    pub software_reopens: u32,
}

type Key = (u32, Viewport);

/// Cache LRU des images converties, indexé par (image, viewport demandé).
struct Cache {
    cap: usize,
    tick: u64,
    map: HashMap<Key, (Arc<DecodedFrame>, u64)>,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Arc<DecodedFrame>> {
        self.tick += 1;
        let (frame, used) = self.map.get_mut(key)?;
        *used = self.tick;
        Some(Arc::clone(frame))
    }

    fn contains(&self, key: &Key) -> bool {
        self.map.contains_key(key)
    }

    fn insert(&mut self, key: Key, frame: Arc<DecodedFrame>) {
        if self.cap == 0 {
            return;
        }
        self.tick += 1;
        self.map.insert(key, (frame, self.tick));
        while self.map.len() > self.cap {
            let oldest = self.map.iter().min_by_key(|(_, (_, used))| *used);
            let Some(oldest) = oldest.map(|(k, _)| *k) else {
                break;
            };
            self.map.remove(&oldest);
        }
    }
}

/// Images envoyées et pas encore sorties suivies au plus en ordre de décodage
/// ([`PtsOrder::Decode`]) : bien au-delà de la profondeur d'un vrai décodeur (réordonnancement
/// d'au plus 16 images en H.264, plus la latence des threads d'images). Au-delà, la plus ancienne
/// est oubliée : son image, si elle sortait encore, ne serait plus attribuée (jamais servie à
/// tort, au pire redemandée).
const DECODE_IN_FLIGHT: usize = 256;

/// Fin du décodage d'une session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainEnd {
    /// Vidage terminé ([`Received::Drained`] après `send_eof`) : toute image envoyée que le
    /// décodeur pouvait produire est sortie.
    Flushed,
    /// Plus rien à envoyer, et le décodeur réclame encore des données après `send_eof`.
    Stalled,
}

/// Décodage en cours depuis le dernier `reset`.
///
/// Attribution d'une image sortie à une AU envoyée, selon l'ordre des PTS de la source
/// ([`AuSource::pts_order`]) :
/// - [`PtsOrder::Presentation`] (R20) : le décodeur sort par PTS croissant ; une image de PTS au
///   plus égal à la dernière sortie (`last_out`) n'est jamais attribuée, et tout ce qui est sous
///   `last_out` est oublié.
/// - [`PtsOrder::Decode`] (ES bruts, C21) : les PTS sont des clés internes strictement
///   croissantes en ordre de décodage, et le décodeur sort dans un autre ordre (POC). Une image
///   n'est attribuée que si son PTS est en attente (`in_flight`) et non ambigu ; une sortie
///   n'oublie que son propre PTS. Un PTS envoyé qui ne dépasse pas le plus grand déjà envoyé dans
///   la session (`max_sent` : PTS déjà en attente ou déjà sorti, ou contrat violé) est ambigu.
///   L'attente est bornée par [`DECODE_IN_FLIGHT`].
///
/// Après une image au début perdu (`unordered`), la présentation suit les règles du décodage : une
/// image est attribuée si elle est en attente, et une sortie n'oublie que son propre PTS. Les PTS y
/// restent uniques (R20) : seul un PTS déjà en attente est ambigu.
#[derive(Debug, Clone)]
struct Session {
    order: PtsOrder,
    /// RAP de départ (`decode_idx`).
    start: u32,
    /// Prochaine AU à envoyer.
    next: u32,
    /// Dernière AU envoyée ; `start` avant le premier envoi.
    last_sent: u32,
    eof_sent: bool,
    /// Fin du décodage de la session : plus aucune image ne sortira.
    drained: Option<DrainEnd>,
    /// `pts` de la dernière image sortie du décodeur (ordre de présentation seulement).
    last_out: Option<i64>,
    /// Plus grand `pts` sorti du décodeur dans la session (les deux ordres).
    max_out: Option<i64>,
    /// Plus grand `pts` envoyé dans la session (ordre de décodage seulement).
    max_sent: Option<i64>,
    /// AU corrompues envoyées (`decode_idx` → erreur).
    corrupt: HashMap<u32, DecodeError>,
    /// Une AU corrompue a été envoyée au décodeur matériel, sans image sortie ni RAP envoyé
    /// depuis : une erreur `Gpu` d'envoi est alors une AU corrompue (R18).
    after_corrupt: bool,
    /// Une image au début perdu a été sautée : RAP à envoyer avant que plus aucune image ne puisse en
    /// dépendre (deux : le suivant a des images de tête). D'ici là, une erreur `Gpu` d'envoi peut être
    /// celle d'une référence absente, même après des images sorties ([`Session::may_miss`]).
    missing: u8,
    /// Dernier RAP envoyé.
    access: Option<FrameEntry>,
    /// Une image au début perdu a été sautée dans la session : l'ordre de sortie n'est plus sûr. Un
    /// décodeur MPEG-2 garde une image de référence jusqu'à la suivante ; si celle-ci est perdue, il
    /// la rend après les B présentées après elle.
    unordered: bool,
    /// `pts` des AU envoyées dont l'image n'est pas encore sortie (au-delà de `last_out` en ordre
    /// de présentation).
    in_flight: BTreeSet<i64>,
    /// `pts` dont l'image sortie n'est jamais attribuée (R20) : envoyés deux fois sans sortie
    /// entre-temps, ou au plus `last_out` (présentation) ou `max_sent` (décodage).
    ambiguous: BTreeSet<i64>,
    /// Couleurs déclarées par la séquence active de chaque AU envoyée (`pts` → couleurs), lues
    /// dans les jeux de paramètres du flux ([`ColorTracker`]) ; retirées à la sortie de l'image.
    colors: HashMap<i64, DeclaredColors>,
}

impl Session {
    fn new(start: u32, order: PtsOrder) -> Session {
        Session {
            order,
            start,
            next: start,
            last_sent: start,
            eof_sent: false,
            drained: None,
            last_out: None,
            max_out: None,
            max_sent: None,
            corrupt: HashMap::new(),
            after_corrupt: false,
            missing: 0,
            access: None,
            unordered: false,
            in_flight: BTreeSet::new(),
            ambiguous: BTreeSet::new(),
            colors: HashMap::new(),
        }
    }

    /// L'image `e` peut manquer d'une référence perdue : aucun RAP n'est envoyé depuis la perte, ou `e`
    /// est une image de tête ou de la fenêtre de reprise du premier qui la suit.
    fn may_miss(&self, e: &FrameEntry) -> bool {
        if e.is_start() {
            return false;
        }
        match (self.missing, &self.access) {
            (0, _) => false,
            (1, Some(rap)) => {
                // Aucune perte depuis ce RAP : elle aurait remis `missing` à 2.
                e.leads(rap, false)
                    || matches!(rap.rap, ma_core::RapKind::Recovery { pres_span, .. }
                        if e.pres_idx < rap.pres_idx.saturating_add(pres_span))
            }
            _ => true,
        }
    }

    /// Image de `pts` jetée par le décodeur : ses couleurs sont oubliées ; rend `pts`.
    fn discarded(&mut self, pts: i64) -> i64 {
        self.colors.remove(&pts);
        pts
    }

    /// Matrice et plage de l'image sortie de `pts`, de taille `full` : celles que déclare la
    /// séquence active de son AU (repli de [`ColorSpec::resolve`] pour ce qui n'est pas déclaré).
    fn color_of(&mut self, pts: i64, full: Size) -> ColorSpec {
        let d = self.colors.remove(&pts).unwrap_or_default();
        ColorSpec::resolve(
            d.matrix_coefficients.and_then(ColorMatrix::from_code),
            d.full_range,
            full.h,
        )
    }

    /// AU de `pts` envoyée : ambiguë si une image de même `pts` est attendue ou déjà sortie.
    fn sent(&mut self, pts: i64) {
        match self.order {
            PtsOrder::Presentation => {
                let late = self.last_out.is_some_and(|out| pts <= out);
                if !self.in_flight.insert(pts) || (late && !self.unordered) {
                    self.ambiguous.insert(pts);
                }
                while self.unordered && self.in_flight.len() > DECODE_IN_FLIGHT {
                    self.in_flight.pop_first();
                }
            }
            PtsOrder::Decode => {
                if self.max_sent.is_some_and(|m| pts <= m) {
                    self.ambiguous.insert(pts);
                }
                self.max_sent = self.max_sent.max(Some(pts));
                self.in_flight.insert(pts);
                while self.in_flight.len() > DECODE_IN_FLIGHT {
                    self.in_flight.pop_first();
                }
                // Un PTS ambigu oublié quitte aussi l'attente : il ne redevient jamais attribuable.
                while self.ambiguous.len() > DECODE_IN_FLIGHT {
                    if let Some(old) = self.ambiguous.pop_first() {
                        self.in_flight.remove(&old);
                    }
                }
            }
        }
    }

    /// L'image `pts` peut être attribuée. Présentation : `pts` non ambigu et au-delà de la
    /// dernière sortie (le décodeur sort par `pts` croissant ; une image de même `pts` qu'une
    /// image déjà sortie est la seconde d'un doublon). Décodage : `pts` en attente et non ambigu.
    fn attributable(&self, pts: i64) -> bool {
        if self.ambiguous.contains(&pts) {
            return false;
        }
        match self.order {
            PtsOrder::Presentation if !self.unordered => self.last_out.is_none_or(|out| pts > out),
            _ => self.in_flight.contains(&pts),
        }
    }

    /// Image `pts` sortie : oublie les `pts` qu'aucune image à venir ne peut plus porter (tous
    /// ceux jusqu'à `pts` en présentation, `pts` seul en décodage).
    fn output(&mut self, pts: i64) {
        self.max_out = self.max_out.max(Some(pts));
        match self.order {
            PtsOrder::Presentation if !self.unordered => {
                self.last_out = Some(pts);
                let keep = pts.saturating_add(1);
                self.in_flight = self.in_flight.split_off(&keep);
                self.ambiguous = self.ambiguous.split_off(&keep);
            }
            _ => {
                self.in_flight.remove(&pts);
            }
        }
    }

    /// Erreur d'une cible dont le PTS est ambigu : en ordre de décodage, la clé interne n'est pas
    /// présentée comme un PTS.
    fn ambiguity(&self, target: &FrameEntry) -> Option<FrameError> {
        self.ambiguous
            .contains(&target.pts)
            .then_some(match self.order {
                PtsOrder::Presentation => FrameError::DuplicatePts {
                    pres_idx: target.pres_idx,
                    pts: target.pts,
                },
                PtsOrder::Decode => FrameError::DuplicateKey {
                    pres_idx: target.pres_idx,
                },
            })
    }

    /// L'image `target`, absente de la sortie, a été sautée par le décodeur sans erreur : son AU a
    /// été envoyée dans la session, n'est ni corrompue ni ambiguë, et le décodeur a prouvé qu'il
    /// ne la sortira plus en sortant des images au-delà d'elle.
    ///
    /// - Présentation : une image de `pts` supérieur est sortie (sortie par `pts` croissant), ou
    ///   le vidage est terminé et au moins une image est sortie (cible en fin de présentation).
    /// - Décodage : vidage terminé, cible encore en attente, et une image envoyée après elle est
    ///   sortie (clé interne supérieure).
    ///
    /// Une image saine que libavcodec ne sort pas est signalée de même : H.264 dont la profondeur
    /// de réordonnancement est sous-estimée au premier GOP, HEVC avec `pic_output_flag = 0`.
    /// Elle était déjà refusée (« absente ») ; seul l'événement compté est nouveau.
    ///
    /// Un décodeur qui ne sort rien (index qui ment sur un RAP) n'est pas jugé ici. Ne vaut que
    /// pour une session partie du point d'accès aléatoire de la cible (voir `Navigator::attempt`).
    fn skipped(&self, target: &FrameEntry) -> bool {
        let sent = (self.start..self.next).contains(&target.decode_idx);
        let clean =
            !self.ambiguous.contains(&target.pts) && !self.corrupt.contains_key(&target.decode_idx);
        let beyond = self.max_out.is_some_and(|out| out > target.pts);
        let flushed = self.drained == Some(DrainEnd::Flushed);
        let proven = match self.order {
            PtsOrder::Presentation => {
                (beyond && !self.unordered) || (flushed && self.max_out.is_some())
            }
            PtsOrder::Decode => flushed && beyond && self.in_flight.contains(&target.pts),
        };
        sent && clean && proven
    }

    /// L'image `target` peut encore sortir de cette session (pour la réutiliser) : présentation,
    /// au-delà de la dernière sortie ; décodage, pas encore envoyée, ou envoyée et en attente.
    fn may_still_output(&self, target: &FrameEntry) -> bool {
        match self.order {
            PtsOrder::Presentation if !self.unordered => {
                self.last_out.is_none_or(|pts| pts < target.pts)
            }
            _ => target.decode_idx >= self.next || self.in_flight.contains(&target.pts),
        }
    }

    /// Après la sortie `pts`, l'image `target` ne peut plus sortir : présentation, sortie par
    /// `pts` croissant au-delà de la cible ; décodage, cible envoyée et plus en attente.
    fn target_passed(&self, target: &FrameEntry, pts: i64) -> bool {
        match self.order {
            PtsOrder::Presentation if !self.unordered => pts > target.pts,
            _ => target.decode_idx < self.next && !self.in_flight.contains(&target.pts),
        }
    }
}

/// Issue d'un essai de décodage.
enum Outcome {
    Found(Arc<DecodedFrame>),
    /// La cible n'est pas sortie ; `corrupt` porte l'erreur de son AU si elle était corrompue.
    Missing {
        corrupt: Option<DecodeError>,
    },
}

/// Navigateur d'images sur une source d'AU.
pub struct Navigator {
    src: Arc<dyn AuSource>,
    factory: Arc<dyn DecoderFactory>,
    pref: ModePref,
    cfg: NavConfig,
    decoder: Box<dyn Decoder>,
    /// Codec du décodeur courant.
    codec: Codec,
    /// Vrai une fois le repli logiciel effectué : il n'a lieu qu'une fois par session.
    fell_back: bool,
    /// Vrai une fois le repli silencieux traité (décodeur rouvert, ou réouverture impossible).
    silent_handled: bool,
    /// Réouvertures en logiciel après un repli silencieux.
    software_reopens: u32,
    session: Option<Session>,
    cache: Cache,
    /// Dernière demande de premier plan ([`Navigator::frame`]).
    last_request: Option<u32>,
    /// Taille d'affichage de la dernière image décodée.
    size: Option<Size>,
    events: EventQueue,
    aus_sent: u64,
    cache_hits: u64,
    buf: Vec<u8>,
    /// Jeux de paramètres lus dans les AU envoyées, pour les couleurs déclarées de chaque image.
    colors: ColorTracker,
}

impl Navigator {
    /// Ouvre un décodeur pour le codec de la 1re image de la source.
    pub fn new(
        src: Arc<dyn AuSource>,
        factory: Arc<dyn DecoderFactory>,
        pref: ModePref,
        cfg: NavConfig,
    ) -> Result<Self, DecodeError> {
        let codec = src.codec_at(0);
        let decoder = factory.open(codec, pref)?;
        Ok(Navigator {
            src,
            factory,
            pref,
            cfg,
            decoder,
            codec,
            fell_back: false,
            silent_handled: false,
            software_reopens: 0,
            session: None,
            cache: Cache {
                cap: cfg.cache_frames,
                tick: 0,
                map: HashMap::new(),
            },
            last_request: None,
            size: None,
            events: EventQueue::default(),
            aus_sent: 0,
            cache_hits: 0,
            buf: Vec::new(),
            colors: ColorTracker::new(codec),
        })
    }

    /// Demande de premier plan : image `pres_idx` (ordre de présentation) pour le viewport `vp`.
    ///
    /// Le sens se déduit de la demande de premier plan précédente : `pres_idx` juste avant elle est
    /// un pas en arrière. Le viewport est validé avant tout appel au décodeur contre `full`, taille
    /// d'affichage de la séquence de l'image si l'appelant la connaît, à défaut contre la taille de
    /// la dernière image décodée ; si aucune n'est connue, il est transmis tel quel (le décodeur le
    /// normalise). L'image rendue porte le viewport demandé et sa taille réelle (`full`).
    ///
    /// Hypothèse : un changement de taille n'arrive qu'à un point de reprise (nouvelle séquence),
    /// donc `full` vaut pour toute la fenêtre décodée depuis le RAP de la cible. Sinon (taille qui
    /// change dans un GOP), le décodeur rend une erreur pour l'image dont le viewport ne tient
    /// pas dans sa taille, jamais une autre image.
    /// `cancel` est consulté entre deux AU : s'il renvoie vrai, la demande échoue en
    /// [`FrameError::Preempted`] et le décodage en cours reste réutilisable.
    pub fn frame(
        &mut self,
        pres_idx: u32,
        vp: Viewport,
        full: Option<Size>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Arc<DecodedFrame>, FrameError> {
        let backward = self
            .last_request
            .is_some_and(|last| pres_idx.checked_add(1) == Some(last));
        let dir = if backward {
            Direction::Backward
        } else {
            Direction::Forward
        };
        let frame = self.request(pres_idx, vp, full, Purpose::View(dir), cancel)?;
        self.last_request = Some(pres_idx);
        Ok(frame)
    }

    /// Demande de préchargement : comme [`Self::frame`] sans taille de séquence, avec la fenêtre
    /// du sens `dir`, sans modifier la dernière demande de premier plan.
    pub fn prefetch_frame(
        &mut self,
        pres_idx: u32,
        vp: Viewport,
        dir: Direction,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Arc<DecodedFrame>, FrameError> {
        self.request(pres_idx, vp, None, Purpose::View(dir), cancel)
    }

    /// Taille d'affichage de la **dernière image décodée** : elle suit les changements de
    /// séquence, ce n'est pas une constante du fichier (pour la taille d'une image précise, voir
    /// `full` de [`Self::frame`]). Si aucune image n'a encore été décodée, décode avec un viewport
    /// minimal la première image décodable, puis, en cas d'échec (hors préemption et erreur de
    /// lecture), les RAP suivants, dans la limite de 8 essais.
    pub fn probe_size(&mut self, cancel: &dyn Fn() -> bool) -> Result<Size, FrameError> {
        if let Some(size) = self.size {
            return Ok(size);
        }
        let mut last_err = None;
        for pres_idx in self.probe_candidates()? {
            match self.fetch(
                pres_idx,
                PROBE_VIEWPORT,
                Purpose::View(Direction::Forward),
                cancel,
            ) {
                Ok(_) => {}
                Err(e @ (FrameError::Preempted | FrameError::Io(_))) => return Err(e),
                Err(e) => last_err = Some(e),
            }
            // La taille a pu être apprise sur une autre image, même en cas d'échec.
            if let Some(size) = self.size {
                return Ok(size);
            }
        }
        Err(last_err.unwrap_or_else(|| {
            FrameError::Decoder(DecodeError {
                kind: DecodeErrorKind::Internal,
                detail: "taille d'image inconnue après décodage".into(),
            })
        }))
    }

    /// Vrai si l'image est en cache pour ce viewport (sans la marquer comme utilisée).
    #[must_use]
    pub fn is_cached(&self, pres_idx: u32, vp: &Viewport) -> bool {
        self.cache.contains(&(pres_idx, *vp))
    }

    /// Mode effectif du décodeur courant.
    #[must_use]
    pub fn mode(&self) -> DecodeMode {
        self.decoder.mode()
    }

    /// Taille d'affichage de la dernière image décodée (elle suit les changements de séquence) ;
    /// `None` avant la première.
    #[must_use]
    pub fn frame_size(&self) -> Option<Size> {
        self.size
    }

    /// Événements émis depuis le dernier appel, au plus [`crate::MAX_PENDING_EVENTS`] (plus un
    /// [`DecodeEvent::Dropped`] en tête si des `CorruptAu` ont été jetés).
    pub fn take_events(&mut self) -> Vec<DecodeEvent> {
        self.events.take()
    }

    #[must_use]
    pub fn stats(&self) -> NavStats {
        NavStats {
            aus_sent: self.aus_sent,
            cache_hits: self.cache_hits,
            decoder: self.decoder.stats(),
            software_reopens: self.software_reopens,
        }
    }

    fn entry_of(&self, pres_idx: u32) -> Option<FrameEntry> {
        self.src
            .decode_idx_of(pres_idx)
            .and_then(|d| self.src.entry(d))
    }

    /// L'image `pres_idx` est de codec `codec`.
    fn in_codec(&self, pres_idx: u32, codec: Codec) -> bool {
        self.src
            .decode_idx_of(pres_idx)
            .is_some_and(|d| self.src.codec_at(d) == codec)
    }

    /// Images à essayer pour apprendre la taille : la première AU décodable (en ordre de
    /// décodage), puis les RAP décodables suivants, 8 au plus en tout.
    fn probe_candidates(&self) -> Result<Vec<u32>, FrameError> {
        let len = self.src.len();
        let not_decodable = |reason| FrameError::NotDecodable {
            pres_idx: 0,
            reason,
        };
        if len == 0 {
            return Err(FrameError::OutOfRange { pres_idx: 0, len });
        }
        let first_rap = (0..len)
            .find(|&d| self.src.entry(d).is_some_and(|e| e.is_start()))
            .ok_or(not_decodable(NotDecodable::BeforeFirstRap))?;
        let decodable = |d: u32| {
            start_for(&*self.src, d).ok()?;
            self.src.entry(d)
        };
        let first = (first_rap..len)
            .find_map(decodable)
            .ok_or(not_decodable(NotDecodable::LeadingOfFirstRap))?;
        let next_raps = (first.decode_idx + 1..len)
            .filter_map(decodable)
            .filter(FrameEntry::is_start);
        Ok(std::iter::once(first)
            .chain(next_raps)
            .take(PROBE_ATTEMPTS)
            .map(|e| e.pres_idx)
            .collect())
    }

    /// Demande validée (numéro d'image, viewport borné par `full` ou la dernière taille), servie
    /// par [`Self::fetch`] selon son usage `purpose`, sans modifier la dernière demande de premier
    /// plan.
    pub(crate) fn request(
        &mut self,
        pres_idx: u32,
        vp: Viewport,
        full: Option<Size>,
        purpose: Purpose,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Arc<DecodedFrame>, FrameError> {
        let len = self.src.len();
        if pres_idx >= len {
            return Err(FrameError::OutOfRange { pres_idx, len });
        }
        // Taille inconnue (aucune image décodée, ou la dernière dans un autre codec) : seuls les
        // viewports vides sont détectables ici.
        let known = self.size.filter(|_| self.in_codec(pres_idx, self.codec));
        let bound = full.or(known).unwrap_or(Size {
            w: u32::MAX,
            h: u32::MAX,
        });
        vp.normalized(bound).map_err(FrameError::Viewport)?;
        self.fetch(pres_idx, vp, purpose, cancel)
    }

    /// `pts` → image des images à convertir : fenêtre autour de la cible, hors images déjà en cache
    /// (la cible y est toujours) ; la cible seule pour une demande proche. Un `pts` porté par
    /// plusieurs images de la fenêtre (index qui viole R20) n'y reste que pour la cible ; les
    /// autres images de ce `pts` ne sont pas converties (une AU de même `pts` effectivement envoyée
    /// rend la cible ambiguë : voir [`Session::sent`]). La fenêtre s'arrête à un changement de codec
    /// (`codec` : celui de la cible) : ce décodeur ne sort aucune image de l'autre côté, où les PTS
    /// peuvent se répéter.
    fn window(
        &self,
        target: u32,
        codec: Codec,
        vp: Viewport,
        purpose: Purpose,
    ) -> HashMap<i64, u32> {
        let last = self.src.len().saturating_sub(1);
        let (lo, hi) = match purpose {
            Purpose::Near => (target, target),
            Purpose::View(Direction::Backward) => {
                (target.saturating_sub(self.cfg.keep_behind), target)
            }
            Purpose::View(Direction::Forward) => {
                (target, target.saturating_add(self.cfg.keep_ahead).min(last))
            }
        };
        let mut map = HashMap::new();
        let mut doubled = HashSet::new();
        let before = (lo..=target).rev();
        let after = target.saturating_add(1)..=hi;
        for p in before
            .take_while(|&p| self.in_codec(p, codec))
            .chain(after.take_while(|&p| self.in_codec(p, codec)))
            .filter(|&p| p == target || !self.cache.contains(&(p, vp)))
        {
            if let Some(e) = self.entry_of(p)
                && map.insert(e.pts, p).is_some()
            {
                doubled.insert(e.pts);
            }
        }
        for pts in doubled {
            map.remove(&pts);
        }
        if let Some(e) = self.entry_of(target) {
            map.insert(e.pts, target);
        }
        map
    }

    /// Image demandée, depuis le cache ou le décodeur, sans validation du viewport.
    ///
    /// Repli logiciel : une erreur `Gpu`, `Device` ou `Internal` d'un décodeur matériel déclenche,
    /// une seule fois par navigateur, la réouverture d'un décodeur logiciel puis un nouvel essai
    /// de la demande depuis son point d'accès aléatoire. `InvalidData` et `Unsupported` ne
    /// déclenchent jamais le repli. Une erreur du décodeur logiciel remonte telle quelle.
    ///
    /// Exception (R18) : après une AU corrompue envoyée au décodeur matériel, une erreur `Gpu`
    /// d'envoi d'une AU qui n'est pas un RAP compte comme une AU corrompue, jusqu'à la prochaine
    /// image sortie, au prochain `reset` ou au premier RAP envoyé (pilote iHD : `EIO` jusqu'au
    /// RAP suivant). Une vraie panne du GPU est ainsi détectée au plus tard au premier envoi de la
    /// session suivante. De même après une image au début perdu, jamais envoyée : jusqu'au
    /// RAP suivant, puis pour ses images de tête et celles de sa fenêtre de reprise, une erreur `Gpu`
    /// est celle de la référence absente. Les autres images n'en dépendent plus : repli.
    fn fetch(
        &mut self,
        pres_idx: u32,
        vp: Viewport,
        purpose: Purpose,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Arc<DecodedFrame>, FrameError> {
        match self.fetch_once(pres_idx, vp, purpose, cancel) {
            Err(FrameError::Decoder(e)) if self.falls_back_on(&e) => {
                if !self.fall_back(pres_idx, &e) {
                    return Err(FrameError::Decoder(e));
                }
                self.fetch_once(pres_idx, vp, purpose, cancel)
            }
            r => r,
        }
    }

    /// Vrai si `e` doit faire basculer en logiciel.
    ///
    /// Le décodeur est considéré matériel s'il l'est (`Hardware`) ou si son mode n'est pas encore
    /// connu (`Unknown` : périphérique attaché, aucune image sortie) alors que le matériel a été
    /// demandé ([`ModePref::Auto`]). Un décodeur ouvert sans périphérique est `Software` dès
    /// l'ouverture : il ne déclenche jamais le repli.
    fn falls_back_on(&self, e: &DecodeError) -> bool {
        let hardware = match self.decoder.mode() {
            DecodeMode::Hardware => true,
            DecodeMode::Unknown => self.pref == ModePref::Auto,
            DecodeMode::Software => false,
        };
        !self.fell_back
            && hardware
            && matches!(
                e.kind,
                DecodeErrorKind::Gpu | DecodeErrorKind::Device | DecodeErrorKind::Internal
            )
    }

    /// Décodeur ouvert pour le codec `codec` : celui en place s'il l'est déjà ; sinon rouvert avec
    /// la préférence du navigateur, ou en logiciel si un repli (silencieux ou non) a eu lieu.
    ///
    /// # Errors
    /// Celle de l'ouverture : le décodeur courant et sa session sont alors gardés.
    fn switch_to(&mut self, codec: Codec) -> Result<(), DecodeError> {
        if codec == self.codec {
            return Ok(());
        }
        let pref = if self.fell_back || self.software_reopens > 0 {
            ModePref::SoftwareOnly
        } else {
            self.pref
        };
        let decoder = self.factory.open(codec, pref)?;
        self.install(decoder, codec);
        Ok(())
    }

    /// Met en place `decoder`, ouvert pour `codec` : session oubliée ; couleurs et taille aussi si
    /// le codec change.
    fn install(&mut self, decoder: Box<dyn Decoder>, codec: Codec) {
        self.decoder = decoder;
        self.session = None;
        if codec != self.codec {
            self.codec = codec;
            self.colors = ColorTracker::new(codec);
            self.size = None;
        }
    }

    /// Remplace le décodeur par un décodeur logiciel, dans le codec de l'image demandée
    /// `pres_idx` ; vide le cache et la session. Rend faux si le décodeur logiciel ne peut pas être
    /// ouvert (le décodeur courant est alors conservé).
    fn fall_back(&mut self, pres_idx: u32, cause: &DecodeError) -> bool {
        let codec = self
            .src
            .decode_idx_of(pres_idx)
            .map_or(self.codec, |d| self.src.codec_at(d));
        let Ok(decoder) = self.factory.open(codec, ModePref::SoftwareOnly) else {
            return false;
        };
        self.fell_back = true;
        self.install(decoder, codec);
        self.cache.map.clear();
        self.events.push(DecodeEvent::FellBackToSoftware {
            reason: cause.to_string(),
            at_pres: Some(pres_idx),
        });
        true
    }

    /// Repli silencieux ([`Decoder::silent_software`]) : le décodeur, ouvert avec un périphérique,
    /// sort des images logicielles sur un seul thread. Une seule fois par navigateur, il est
    /// remplacé par un décodeur [`ModePref::SoftwareOnly`] (multi-thread). Aucun
    /// [`DecodeEvent::FellBackToSoftware`] : le mode réel était déjà logiciel. Rend vrai si le
    /// décodeur a été remplacé ; s'il ne peut pas l'être, le décodeur courant est gardé.
    fn reopen_if_silent(&mut self) -> bool {
        if self.silent_handled || !self.decoder.silent_software() {
            return false;
        }
        self.silent_handled = true;
        let Ok(decoder) = self.factory.open(self.codec, ModePref::SoftwareOnly) else {
            return false;
        };
        self.decoder = decoder;
        self.software_reopens += 1;
        true
    }

    fn fetch_once(
        &mut self,
        pres_idx: u32,
        vp: Viewport,
        purpose: Purpose,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Arc<DecodedFrame>, FrameError> {
        if let Some(frame) = self.cache.get(&(pres_idx, vp)) {
            self.cache_hits += 1;
            return Ok(frame);
        }
        let len = self.src.len();
        let target = self
            .entry_of(pres_idx)
            .ok_or(FrameError::OutOfRange { pres_idx, len })?;
        let start = start_for(&*self.src, target.decode_idx)
            .map_err(|reason| FrameError::NotDecodable { pres_idx, reason })?;
        let wanted = Wanted {
            frames: self.window(pres_idx, self.src.codec_at(target.decode_idx), vp, purpose),
            vp,
            cache: purpose != Purpose::Near,
        };
        // Un seul nouvel essai, depuis le RAP, et seulement si le premier poursuivait un décodage.
        for restart in [false, true] {
            match self.attempt(&target, start, &wanted, restart, cancel)? {
                (Outcome::Found(frame), _) => return Ok(frame),
                (Outcome::Missing { corrupt: Some(e) }, _) => return Err(FrameError::Decoder(e)),
                (Outcome::Missing { corrupt: None }, true) => {}
                (Outcome::Missing { corrupt: None }, false) => break,
            }
        }
        Err(FrameError::Decoder(DecodeError {
            kind: DecodeErrorKind::InvalidData,
            detail: format!("image {pres_idx} absente de la sortie du décodeur"),
        }))
    }

    /// Un essai : poursuit le décodage en cours si possible (jamais si `restart`), sinon repart de
    /// `start`. Rend aussi vrai si le décodage en cours a été poursuivi. Une erreur du décodeur
    /// autre que `InvalidData` abandonne le décodage en cours. Le décodeur est d'abord remplacé si la
    /// cible est d'un autre codec ([`Self::switch_to`]).
    fn attempt(
        &mut self,
        target: &FrameEntry,
        start: u32,
        wanted: &Wanted,
        restart: bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Outcome, bool), FrameError> {
        self.switch_to(self.src.codec_at(target.decode_idx))
            .map_err(FrameError::Decoder)?;
        let limit = self.limit_for(target);
        let kept = self.session.take();
        let reusable = |s: &Session| {
            s.start <= start
                && (start..=limit).contains(&s.next)
                && s.drained.is_none()
                // Après `send_eof`, aucune AU ne peut plus être envoyée.
                && (!s.eof_sent || !self.has_input(s))
                && s.may_still_output(target)
        };
        let (mut session, reused) = match kept {
            Some(s) if !restart && reusable(&s) => (s, true),
            _ => {
                self.decoder.reset();
                (Session::new(start, self.src.pts_order()), false)
            }
        };
        let mut r = self.run(&mut session, target, limit, wanted, cancel);
        // Image sautée sans erreur (`FFmpeg` 8 : NAL indécodable ignorée) : signalée comme une AU
        // corrompue. Seulement dans une session neuve, partie du RAP de la cible : une session
        // poursuivie peut venir d'un autre départ, et `fetch_once` refait alors un essai. Avec les
        // threads d'images de `FFmpeg` 6 et 7, un `CorruptAu` déjà imputé (à tort) à une autre AU
        // par la branche « erreur différée » de `run` peut doubler celui-ci (docs/05).
        if !reused && matches!(r, Ok(Outcome::Missing { corrupt: None })) && session.skipped(target)
        {
            let e = DecodeError {
                kind: DecodeErrorKind::InvalidData,
                detail: format!(
                    "image {} sautée par le décodeur (AU acceptée sans erreur, aucune image)",
                    target.pres_idx
                ),
            };
            self.record_corrupt(&mut session, target.decode_idx, e.clone());
            r = Ok(Outcome::Missing { corrupt: Some(e) });
        }
        if !matches!(r, Err(FrameError::Decoder(_))) {
            self.session = Some(session);
        }
        r.map(|outcome| (outcome, reused))
    }

    /// La prochaine AU de la session existe et va au décodeur courant : ni fin de la source, ni
    /// changement de codec (l'ancien décodeur est alors vidé, comme en fin de fichier).
    fn has_input(&self, s: &Session) -> bool {
        s.next < self.src.len() && self.src.codec_at(s.next) == self.codec
    }

    /// Dernière AU envoyée pour atteindre `target` : `reorder_margin + latency` AU au-delà, sans
    /// compter les images au début perdu, qui ne sont pas envoyées.
    fn limit_for(&self, target: &FrameEntry) -> u32 {
        let mut left = self
            .cfg
            .reorder_margin
            .saturating_add(self.decoder.latency());
        let mut at = target.decode_idx;
        while left > 0
            && let Some(e) = at.checked_add(1).and_then(|d| self.src.entry(d))
        {
            at = e.decode_idx;
            left -= u32::from(!e.start_lost);
        }
        at.saturating_add(left)
    }

    /// AU `decode_idx` corrompue : événement [`DecodeEvent::CorruptAu`] et erreur notée dans la
    /// session (rendue si l'image de cette AU est demandée et ne sort pas du décodeur ; si elle
    /// sort, elle est rendue avec son drapeau `corrupt`, sans erreur), puis le décodage continue.
    fn record_corrupt(&mut self, s: &mut Session, decode_idx: u32, e: DecodeError) {
        self.events.push(DecodeEvent::CorruptAu {
            decode_idx,
            detail: e.detail.clone(),
        });
        s.corrupt.insert(decode_idx, e);
    }

    /// Envoie l'AU `s.next` au décodeur. Une AU corrompue (`InvalidData`, ou `Gpu` toléré après
    /// une AU corrompue ou perdue, R18) est notée et le décodage continue. Une image au début perdu est
    /// sautée sans être lue : son AU, parfois vide, n'est pas un échec du décodeur.
    fn send_next(&mut self, s: &mut Session) -> Result<(), FrameError> {
        let d = s.next;
        let entry = self.src.entry(d).ok_or_else(|| {
            FrameError::Io(AuReadError::Other {
                kind: std::io::ErrorKind::InvalidInput,
                detail: format!("entrée {d} absente de l'index"),
            })
        })?;
        if entry.start_lost {
            s.next += 1;
            s.missing = 2;
            s.unordered = true;
            return Ok(());
        }
        self.src.read_au(d, &mut self.buf).map_err(FrameError::Io)?;
        s.colors.insert(entry.pts, self.colors.au(&self.buf));
        self.aus_sent += 1;
        s.next += 1;
        s.last_sent = d;
        if entry.is_start() {
            s.after_corrupt = false;
            s.missing = s.missing.saturating_sub(1);
            s.access = Some(entry);
        }
        let missing = s.may_miss(&entry);
        s.sent(entry.pts);
        match self.decoder.send(entry.pts, &self.buf) {
            Ok(()) => {}
            Err(e) if e.kind == DecodeErrorKind::InvalidData => {
                s.after_corrupt |= self.decoder.mode() != DecodeMode::Software;
                self.record_corrupt(s, d, e);
            }
            // Pilote iHD : après une AU corrompue, `EIO` à chaque envoi jusqu'au RAP
            // suivant (R18). Sur un RAP, l'erreur redevient `Gpu` et déclenche le repli.
            // De même pour une image dont une référence est perdue.
            Err(e) if e.kind == DecodeErrorKind::Gpu && (s.after_corrupt || missing) => {
                let cause = if missing {
                    "une image perdue"
                } else {
                    "une AU corrompue"
                };
                let e = DecodeError {
                    kind: DecodeErrorKind::InvalidData,
                    detail: format!("après {cause} : {}", e.detail),
                };
                self.record_corrupt(s, d, e);
            }
            Err(e) => return Err(FrameError::Decoder(e)),
        }
        Ok(())
    }

    /// Décode jusqu'à la cible. À la première image d'un repli silencieux, le décodeur est
    /// rouvert en logiciel ([`Self::reopen_if_silent`]) et le décodage repart du RAP de départ.
    fn run(
        &mut self,
        s: &mut Session,
        target: &FrameEntry,
        mut limit: u32,
        wanted: &Wanted,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Outcome, FrameError> {
        let vp = wanted.vp;
        let want = |pts: i64| wanted.frames.contains_key(&pts).then_some(vp);
        let missing = |s: &Session| Outcome::Missing {
            corrupt: s.corrupt.get(&target.decode_idx).cloned(),
        };
        let ambiguous = |s: &Session| s.ambiguity(target);
        let mut receive_errors = 0;
        loop {
            if let Some(e) = ambiguous(s) {
                return Err(e);
            }
            loop {
                let received = match self.decoder.receive(&want) {
                    Ok(r) => {
                        receive_errors = 0;
                        r
                    }
                    // Erreur différée (threads d'images) : tolérée comme celle de `send`. Elle porte
                    // sur une AU déjà envoyée, au plus `latency` AU plus tôt, sans que le décodeur
                    // dise laquelle. On l'impute à la dernière AU envoyée (la plus plausible : celle
                    // dont l'envoi a déclenché le décodage en échec quand la latence est nulle), ou
                    // au RAP de départ si rien n'a été envoyé. Avec les threads d'images de
                    // `FFmpeg` 6 et 7, cette imputation peut viser une AU saine : un `CorruptAu`
                    // mal attribué (déjà le cas avant l'ajout de `Session::skipped`), auquel peut
                    // s'ajouter, pour la bonne AU, celui de `attempt` (image sautée) : double
                    // événement possible, consigné dans docs/05.
                    Err(e)
                        if e.kind == DecodeErrorKind::InvalidData
                            && receive_errors < MAX_RECEIVE_ERRORS =>
                    {
                        receive_errors += 1;
                        self.record_corrupt(s, s.last_sent, e);
                        continue;
                    }
                    Err(e) => return Err(FrameError::Decoder(e)),
                };
                let output = matches!(
                    received,
                    Received::Discarded { .. } | Received::Frame { .. }
                );
                if output && self.reopen_if_silent() {
                    // Décodeur neuf : nouvelle session depuis le RAP, avec sa propre latence.
                    *s = Session::new(s.start, s.order);
                    limit = self.limit_for(target);
                    break;
                }
                if output {
                    s.after_corrupt = false;
                }
                let pts = match received {
                    Received::NeedInput => break,
                    Received::Drained => {
                        s.drained = Some(DrainEnd::Flushed);
                        break;
                    }
                    Received::Discarded { pts } => s.discarded(pts),
                    Received::Frame {
                        pts,
                        image,
                        corrupt,
                        full,
                    } => {
                        let color = s.color_of(pts, full);
                        self.size = Some(full);
                        if let Some(&pres_idx) =
                            wanted.frames.get(&pts).filter(|_| s.attributable(pts))
                        {
                            let frame = Arc::new(DecodedFrame {
                                pres_idx,
                                viewport: vp,
                                image,
                                corrupt,
                                full,
                                color,
                                blocks: None,
                            });
                            if wanted.cache {
                                self.cache.insert((pres_idx, vp), Arc::clone(&frame));
                            }
                            if pres_idx == target.pres_idx {
                                s.output(pts);
                                return Ok(Outcome::Found(frame));
                            }
                        }
                        pts
                    }
                };
                s.output(pts);
                if s.target_passed(target, pts) {
                    // La cible a été sautée (voir `Session`).
                    return Ok(missing(s));
                }
            }
            if s.drained.is_some() {
                return Ok(missing(s));
            }
            if !s.eof_sent && s.next <= limit && self.has_input(s) {
                if cancel() {
                    return Err(FrameError::Preempted);
                }
                self.send_next(s)?;
            } else if !s.eof_sent {
                self.decoder.send_eof().map_err(FrameError::Decoder)?;
                s.eof_sent = true;
            } else {
                // Plus rien à envoyer et le décodeur réclame encore des données.
                s.drained = Some(DrainEnd::Stalled);
                return Ok(missing(s));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashSet;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering::SeqCst;

    use super::*;
    use crate::fake::{FAKE_SIZE, FakeFactory, FakeSource, oracle};
    use crate::{AuReadError, DecodeErrorKind, FrameEntry, MAX_PENDING_EVENTS, Rect};

    /// Petit viewport réduit : images légères, oracle lisible.
    fn small() -> Viewport {
        Viewport::fit(FAKE_SIZE, Size { w: 64, h: 36 })
    }

    fn nav_with(factory: FakeFactory) -> Navigator {
        let src = Arc::new(factory.source.clone());
        Navigator::new(src, Arc::new(factory), ModePref::Auto, NavConfig::default()).unwrap()
    }

    fn nav(src: &FakeSource) -> Navigator {
        nav_with(FakeFactory::new(src))
    }

    fn never() -> bool {
        false
    }

    fn get(nav: &mut Navigator, pres: u32) -> Arc<DecodedFrame> {
        let f = nav.frame(pres, small(), None, &never).unwrap();
        assert_eq!(f.pres_idx, pres);
        assert_eq!(oracle(&f.image), Some(pres), "oracle de l'image {pres}");
        f
    }

    /// Générateur pseudo-aléatoire déterministe (LCG).
    struct Lcg(u64);
    impl Lcg {
        fn below(&mut self, n: u32) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((self.0 >> 33) % u64::from(n)).unwrap()
        }
    }

    /// Demande `pres` ; une fois sur trois, d'abord avec un `cancel` vrai après k AU (k < 5),
    /// puis à nouveau sans préemption.
    fn get_maybe_preempted(nav: &mut Navigator, rng: &mut Lcg, pres: u32) -> Arc<DecodedFrame> {
        if rng.below(3) == 0 {
            let k = rng.below(5);
            let calls = Cell::new(0);
            let cancel = || {
                calls.set(calls.get() + 1);
                calls.get() > k
            };
            match nav.frame(pres, small(), None, &cancel) {
                Ok(f) => {
                    assert_eq!((f.pres_idx, oracle(&f.image)), (pres, Some(pres)));
                    return f;
                }
                Err(e) => assert_eq!(e, FrameError::Preempted),
            }
        }
        get(nav, pres)
    }

    #[ma_trace::covers("NAV.ORACLE.01")]
    #[test]
    fn every_requested_frame_is_the_one_returned() {
        for latency in [0, 1, 4] {
            for src in [
                FakeSource::closed_gops(20, 24, 2),
                FakeSource::open_gops(20, 24, 2),
            ] {
                let mut nav = nav_with(FakeFactory {
                    latency,
                    ..FakeFactory::new(&src)
                });
                let mut rng = Lcg(0x5eed);
                // Les deux premières images d'un flux ouvert (RASL du premier CRA) sont
                // indécodables.
                let first = 2;
                let mut at = first;
                for _ in 0..50 {
                    at = first + rng.below(src.len() - first);
                    assert!(!get_maybe_preempted(&mut nav, &mut rng, at).corrupt);
                }
                let at = at.clamp(first + 20, src.len() - 21);
                for p in at..=at + 20 {
                    get_maybe_preempted(&mut nav, &mut rng, p);
                }
                for p in (at..at + 20).rev() {
                    get_maybe_preempted(&mut nav, &mut rng, p);
                }
                assert_eq!(nav.take_events(), []);
            }
        }
    }

    #[test]
    fn sequential_step_continues_decoding() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let mut nav = nav(&src);
        get(&mut nav, 30);
        let before = nav.stats().aus_sent;
        for p in 31..=40 {
            get(&mut nav, p);
        }
        let sent = nav.stats().aus_sent - before;
        assert!(
            sent <= 10 + 4,
            "{sent} AU envoyées pour 10 images suivantes"
        );
    }

    #[test]
    fn step_across_gop_does_not_restart() {
        // GOP fermé (IDR en 24) et GOP ouvert (CRA en 26, RASL 24 et 25 dépendant du GOP 0).
        for src in [
            FakeSource::closed_gops(4, 24, 2),
            FakeSource::open_gops(4, 24, 2),
        ] {
            let mut nav = nav(&src);
            get(&mut nav, 18);
            let before = nav.stats().aus_sent;
            for p in 19..=32 {
                get(&mut nav, p);
            }
            let sent = nav.stats().aus_sent - before;
            assert!(
                sent <= 14 + 4,
                "{sent} AU envoyées pour 14 images suivantes"
            );
        }
    }

    #[test]
    fn duplicate_pts_never_serves_a_wrong_frame() {
        // R20 : l'AU 3 porte le PTS de l'AU 1. Le décodeur factice (sortie par PTS) rend alors
        // l'image 3 sous ce PTS : elle ne doit jamais être servie comme image 1 (ni l'inverse).
        let base = FakeSource::closed_gops(1, 8, 0);
        let dup = base.entry(1).unwrap().pts;
        let entries: Vec<FrameEntry> = (0..base.len())
            .map(|d| {
                let mut e = base.entry(d).unwrap();
                if d == 3 {
                    e.pts = dup;
                }
                e
            })
            .collect();
        let src = FakeSource::from_entries(base.codec(), entries);
        for (pres, dir) in [
            (1, Direction::Backward),
            (1, Direction::Forward),
            (3, Direction::Backward),
            (3, Direction::Forward),
        ] {
            let mut f = FakeFactory::new(&src);
            f.latency = 4;
            let mut nav = nav_with(f);
            match nav.prefetch_frame(pres, small(), dir, &never) {
                Ok(frame) => assert_eq!(
                    oracle(&frame.image),
                    Some(pres),
                    "image {pres} ({dir:?}) : mauvaise image servie"
                ),
                Err(e) => assert!(
                    matches!(e, FrameError::DuplicatePts { pres_idx, .. } if pres_idx == pres),
                    "image {pres} ({dir:?}) : erreur inattendue {e:?}"
                ),
            }
            // Les images voisines servies restent exactes.
            for p in [0, 2, 4, 5] {
                let frame = nav.frame(p, small(), None, &never).unwrap();
                assert_eq!(oracle(&frame.image), Some(p), "image {p}");
            }
        }
    }

    #[test]
    fn backward_step_converts_window_behind() {
        let src = FakeSource::closed_gops(3, 60, 2);
        let mut nav = nav(&src);
        get(&mut nav, 100);
        get(&mut nav, 99);
        let cfg = NavConfig::default();
        for p in 99 - cfg.keep_behind..=99 {
            assert!(nav.is_cached(p, &small()), "image {p} absente du cache");
        }
        let (sent, hits) = (nav.stats().aus_sent, nav.stats().cache_hits);
        for p in (99 - cfg.keep_behind..99).rev() {
            get(&mut nav, p);
        }
        assert_eq!(nav.stats().aus_sent, sent);
        assert_eq!(nav.stats().cache_hits, hits + u64::from(cfg.keep_behind));
    }

    #[test]
    fn discarded_frames_are_not_converted() {
        let src = FakeSource::closed_gops(4, 60, 2);
        let mut nav = nav(&src);
        nav.probe_size(&never).unwrap();
        let before = nav.stats().decoder.converted;
        get(&mut nav, 150);
        let converted = nav.stats().decoder.converted - before;
        let window = u64::from(NavConfig::default().keep_ahead) + 1;
        assert!(converted <= window + 1, "{converted} images converties");
        assert!(!nav.is_cached(149, &small()));
        assert!(!nav.is_cached(120, &small()));
    }

    #[test]
    fn cache_is_keyed_by_viewport() {
        let src = FakeSource::closed_gops(2, 24, 2);
        let mut nav = nav(&src);
        let crop = Viewport::region_1to1(
            FAKE_SIZE,
            Rect {
                x: 100,
                y: 50,
                w: 32,
                h: 16,
            },
        );
        let a = get(&mut nav, 10);
        assert!(!nav.is_cached(10, &crop));
        let b = nav.frame(10, crop, None, &never).unwrap();
        assert_eq!(oracle(&b.image), Some(10));
        assert_eq!(b.viewport, crop);
        assert_eq!(b.image.size, Size { w: 32, h: 16 });
        assert_ne!(a.image.size, b.image.size);
        assert!(nav.is_cached(10, &small()) && nav.is_cached(10, &crop));
        let hits = nav.stats().cache_hits;
        let again = get(&mut nav, 10);
        assert!(Arc::ptr_eq(&a, &again));
        assert_eq!(nav.stats().cache_hits, hits + 1);
    }

    #[test]
    fn last_frame_is_served_after_drain() {
        for src in [
            FakeSource::closed_gops(2, 24, 2),
            FakeSource::open_gops(2, 24, 2),
        ] {
            let last = src.len() - 1;
            // Saut direct sur la dernière image.
            let mut nav = nav(&src);
            get(&mut nav, last);
            // Pas à pas jusqu'à la dernière image.
            let mut nav = self::nav(&src);
            for p in last - 6..=last {
                get(&mut nav, p);
            }
            // Retour en arrière depuis la fin.
            for p in (last - 6..last).rev() {
                get(&mut nav, p);
            }
        }
    }

    #[test]
    fn corrupt_au_does_not_fail_whole_gop() {
        // GOP 1 = images 24 à 47 (sans B : décodage = présentation) ; AU 30 corrompue.
        let src = FakeSource::closed_gops(3, 24, 0).with_corrupt(HashSet::from([30]));
        let mut nav = nav(&src);
        for p in 24..30 {
            assert!(!get(&mut nav, p).corrupt, "image {p}");
        }
        let err = nav.frame(30, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        for p in 31..48 {
            assert!(get(&mut nav, p).corrupt, "image {p}");
        }
        assert!(!get(&mut nav, 48).corrupt);
        let events = nav.take_events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(matches!(
            events[0],
            DecodeEvent::CorruptAu { decode_idx: 30, .. }
        ));
        assert_eq!(nav.take_events(), []);
    }

    /// Une AU au début perdu n'est ni lue ni envoyée, et n'est jamais prise pour un échec du décodeur.
    #[ma_trace::covers("LOST.UI.02")]
    #[test]
    fn navigator_skips_start_lost() {
        // P du 1er GOP, IDR du 2e, et une B du 3e.
        let lost = [6, 24, 50];
        for latency in [0, 1, 4] {
            let src = lost.into_iter().fold(
                FakeSource::closed_gops(4, 24, 2),
                FakeSource::with_start_lost,
            );
            assert_eq!(src.entry(50).unwrap().pres_idx, 49);
            let factory = FakeFactory {
                latency,
                ..FakeFactory::new(&src)
            };
            let log = Arc::clone(&factory.log);
            let mut nav = nav_with(factory);
            let order = (0..src.len()).chain((0..src.len()).rev());
            for p in order {
                let d = src.decode_idx_of(p).unwrap();
                if lost.contains(&d) {
                    assert_eq!(
                        nav.frame(p, small(), None, &never),
                        Err(FrameError::NotDecodable {
                            pres_idx: p,
                            reason: NotDecodable::StartLost
                        })
                    );
                } else {
                    get(&mut nav, p);
                }
            }
            assert_eq!(nav.take_events(), []);
            let sent = &log.lock().unwrap().sent;
            assert!(lost.iter().all(|d| !sent.contains(d)), "{latency}");
        }
    }

    /// Des images perdues qui se suivent ne comptent pas dans la marge de réordonnancement : la
    /// lecture se poursuit au-delà d'elles sans repartir du point d'accès.
    #[test]
    fn lost_run_does_not_restart_decoding() {
        let src = (10..60).fold(
            FakeSource::closed_gops(2, 100, 0),
            FakeSource::with_start_lost,
        );
        let factory = FakeFactory::new(&src);
        let log = Arc::clone(&factory.log);
        let mut nav = nav_with(factory);
        for p in (0..10).chain(60..90) {
            get(&mut nav, p);
        }
        let sent = log.lock().unwrap().sent.clone();
        let once: HashSet<u32> = sent.iter().copied().collect();
        assert_eq!(sent.len(), once.len(), "AU envoyées deux fois : {sent:?}");
    }

    /// Erreur différée rendue après le saut d'une image perdue : imputée à la dernière AU envoyée,
    /// jamais à l'image perdue.
    #[test]
    fn deferred_error_is_not_blamed_on_a_lost_picture() {
        let src = FakeSource::closed_gops(1, 24, 0)
            .with_corrupt(HashSet::from([10]))
            .with_start_lost(11)
            .with_start_lost(12);
        let mut nav = nav_with(FakeFactory {
            deferred_corruption: true,
            deferred_by: 2,
            ..FakeFactory::new(&src)
        });
        get(&mut nav, 20);
        let events = nav.take_events();
        assert!(
            matches!(events[..], [DecodeEvent::CorruptAu { decode_idx: 10, .. }]),
            "{events:?}"
        );
    }

    #[test]
    fn deferred_invalid_data_from_receive_is_tolerated() {
        // Même scénario, mais l'erreur de l'AU 30 remonte au `receive` qui suit son envoi
        // (threads d'images de libavcodec) : la session continue comme pour `send`.
        let src = FakeSource::closed_gops(3, 24, 0).with_corrupt(HashSet::from([30]));
        let mut nav = nav_with(FakeFactory {
            deferred_corruption: true,
            ..FakeFactory::new(&src)
        });
        for p in 24..30 {
            assert!(!get(&mut nav, p).corrupt, "image {p}");
        }
        let sent = nav.stats().aus_sent;
        let err = nav.frame(30, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        for p in 31..48 {
            assert!(get(&mut nav, p).corrupt, "image {p}");
        }
        assert!(!get(&mut nav, 48).corrupt);
        // Décodage poursuivi sans repartir du RAP : une AU par image, plus la latence.
        assert!(nav.stats().aus_sent - sent <= 19 + 2, "{:?}", nav.stats());
        let events = nav.take_events();
        assert!(
            matches!(events[..], [DecodeEvent::CorruptAu { decode_idx: 30, .. }]),
            "{events:?}"
        );
    }

    #[test]
    fn every_au_corrupt_with_deferred_errors() {
        // Toutes les AU corrompues, erreurs différées : rien ne sort, la cible est signalée
        // corrompue, une fois chaque AU envoyée.
        let src = FakeSource::closed_gops(1, 24, 0).with_corrupt((0..24).collect());
        let mut nav = nav_with(FakeFactory {
            deferred_corruption: true,
            ..FakeFactory::new(&src)
        });
        let err = nav.frame(5, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        let events = nav.take_events();
        assert!(events.len() >= 6, "{events:?}");
        assert!(
            events
                .iter()
                .all(|e| matches!(e, DecodeEvent::CorruptAu { .. }))
        );
    }

    #[test]
    fn cancel_returns_preempted_and_resumes() {
        let src = FakeSource::closed_gops(4, 24, 2);
        let factory = FakeFactory::new(&src);
        // Nombre d'AU du plan de décodage, calculé depuis la source (pas depuis un autre Navigator).
        let expected = factory.aus_until_output(60);
        assert!(expected > 3, "la préemption doit tomber avant la fin");

        let mut nav = nav_with(factory);
        nav.probe_size(&never).unwrap();
        let calls = Cell::new(0);
        let after_three = || {
            calls.set(calls.get() + 1);
            calls.get() > 3
        };
        let before = nav.stats().aus_sent;
        assert_eq!(
            nav.frame(60, small(), None, &after_three),
            Err(FrameError::Preempted)
        );
        assert_eq!(nav.stats().aus_sent, before + 3);
        get(&mut nav, 60);
        assert_eq!(nav.stats().aus_sent - before, expected);
    }

    #[test]
    fn probe_viewport_is_accepted_by_hardware_scalers() {
        // Le VPP VA-API refuse les sorties de moins de 16 pixels.
        const { assert!(PROBE_SIDE >= 16) };
        assert_eq!(PROBE_VIEWPORT.out.w, PROBE_VIEWPORT.region.w);
        assert_eq!(PROBE_VIEWPORT.out.h, PROBE_VIEWPORT.region.h);
    }

    #[test]
    fn frame_size_is_learnt_and_probed() {
        let src = FakeSource::closed_gops(2, 24, 2);
        let mut nav = nav_with(FakeFactory {
            size: Size { w: 640, h: 360 },
            ..FakeFactory::new(&src)
        });
        assert_eq!(nav.frame_size(), None);
        assert_eq!(nav.mode(), DecodeMode::Unknown);
        assert_eq!(nav.probe_size(&never), Ok(Size { w: 640, h: 360 }));
        assert_eq!(nav.frame_size(), Some(Size { w: 640, h: 360 }));
        assert_eq!(nav.mode(), DecodeMode::Hardware);
        let sent = nav.stats().aus_sent;
        assert_eq!(nav.probe_size(&never), Ok(Size { w: 640, h: 360 }));
        assert_eq!(nav.stats().aus_sent, sent);
        let f = nav.frame(5, small(), None, &never).unwrap();
        assert_eq!(f.full, Size { w: 640, h: 360 });
        assert_eq!(f.viewport, small());

        // Sans sondage préalable, la première demande apprend la taille.
        let mut nav = self::nav(&src);
        get(&mut nav, 30);
        assert_eq!(nav.frame_size(), Some(FAKE_SIZE));
    }

    #[test]
    fn probe_skips_undecodable_head() {
        let src = FakeSource::starting_mid_gop(2, 24, 2, 5);
        let mut nav = nav(&src);
        assert_eq!(nav.probe_size(&never), Ok(FAKE_SIZE));
        let empty = FakeSource::closed_gops(0, 24, 2);
        assert_eq!(
            self::nav(&empty).probe_size(&never),
            Err(FrameError::OutOfRange {
                pres_idx: 0,
                len: 0
            })
        );
        let no_rap = FakeSource::starting_mid_gop(0, 24, 2, 5);
        assert!(matches!(
            self::nav(&no_rap).probe_size(&never),
            Err(FrameError::NotDecodable {
                reason: NotDecodable::BeforeFirstRap,
                ..
            })
        ));
        let entry = |rap| FrameEntry {
            decode_idx: 0,
            pres_idx: 0,
            pts: 0,
            picture: crate::PictureType::I,
            rap,
            leading: crate::Leading::None,
            start_lost: false,
        };
        let recovery_only = FakeSource::from_entries(
            crate::Codec::H264,
            vec![entry(crate::RapKind::Recovery {
                pres_span: 4,
                broken_link: false,
                exact: true,
            })],
        );
        assert!(matches!(
            self::nav(&recovery_only).probe_size(&never),
            Err(FrameError::NotDecodable {
                reason: NotDecodable::LeadingOfFirstRap,
                ..
            })
        ));
    }

    #[test]
    fn invalid_requests_are_errors_not_panics() {
        let src = FakeSource::open_gops(2, 24, 2);
        let mut nav = nav(&src);
        assert_eq!(
            nav.frame(48, small(), None, &never),
            Err(FrameError::OutOfRange {
                pres_idx: 48,
                len: 48
            })
        );
        assert_eq!(
            nav.frame(u32::MAX, small(), None, &never),
            Err(FrameError::OutOfRange {
                pres_idx: u32::MAX,
                len: 48
            })
        );
        assert_eq!(
            nav.frame(1, small(), None, &never),
            Err(FrameError::NotDecodable {
                pres_idx: 1,
                reason: NotDecodable::LeadingOfFirstRap
            })
        );
        nav.probe_size(&never).unwrap();
        let sent = nav.stats().aus_sent;
        let outside = Viewport {
            region: Rect {
                x: 5000,
                y: 0,
                w: 10,
                h: 10,
            },
            out: Size { w: 10, h: 10 },
        };
        assert_eq!(
            nav.frame(10, outside, None, &never),
            Err(FrameError::Viewport(ViewportError::Empty))
        );
        let empty_out = Viewport {
            out: Size { w: 0, h: 0 },
            ..small()
        };
        assert_eq!(
            nav.frame(10, empty_out, None, &never),
            Err(FrameError::Viewport(ViewportError::Empty))
        );
        assert_eq!(nav.stats().aus_sent, sent);
        // Après une erreur, la navigation continue.
        get(&mut nav, 10);
    }

    /// M5 (report M1 T4) : la taille d'image suit la séquence ; `full` (taille de la séquence,
    /// donnée par l'appelant) borne le viewport à la place de la taille de la dernière image.
    #[test]
    fn viewport_is_bounded_by_the_sequence_size() {
        const HD: Size = Size { w: 1920, h: 1080 };
        const SMALL: Size = Size { w: 1280, h: 720 };
        let src = FakeSource::closed_gops(4, 10, 0).with_size_change(20, SMALL);
        let mut nav = nav_with(FakeFactory {
            size: HD,
            ..FakeFactory::new(&src)
        });
        assert_eq!(nav.probe_size(&never), Ok(HD));
        let f = nav
            .frame(25, Viewport::fit(SMALL, SMALL), Some(SMALL), &never)
            .unwrap();
        assert_eq!((f.pres_idx, oracle(&f.image)), (25, Some(25)));
        assert_eq!(f.full, SMALL);
        assert_eq!(
            f.viewport.region,
            Rect {
                x: 0,
                y: 0,
                w: 1280,
                h: 720
            }
        );
        assert_eq!(nav.frame_size(), Some(SMALL));
        // Région hors de la dernière image décodée, mais dans la séquence demandée : acceptée.
        let corner = Viewport::region_1to1(
            HD,
            Rect {
                x: 1600,
                y: 800,
                w: 64,
                h: 64,
            },
        );
        assert_eq!(
            nav.frame(5, corner, None, &never),
            Err(FrameError::Viewport(ViewportError::Empty))
        );
        let f = nav.frame(5, corner, Some(HD), &never).unwrap();
        assert_eq!((f.full, f.image.size), (HD, Size { w: 64, h: 64 }));
        let f = nav
            .frame(5, Viewport::fit(HD, HD), Some(HD), &never)
            .unwrap();
        assert_eq!(f.full, HD);
        assert_eq!(nav.frame_size(), Some(HD));
    }

    /// Mineur de revue de M5 : hors de l'hypothèse de [`Navigator::frame`] (la taille change dans
    /// un GOP, pas à un point de reprise), l'image dont le viewport ne tient pas dans sa taille
    /// réelle rend une erreur du décodeur, jamais une autre image ; la navigation continue.
    #[test]
    fn size_change_inside_a_gop_gives_an_error_never_another_frame() {
        const HD: Size = Size { w: 1920, h: 1080 };
        const SMALL: Size = Size { w: 1280, h: 720 };
        // RAP 20, nouvelle taille à partir de l'image 25 (pas un RAP).
        let src = FakeSource::closed_gops(4, 10, 0).with_size_change(25, SMALL);
        let rap_of = |p: u32| src.entry(src.decode_idx_of(p).unwrap()).unwrap().rap;
        assert_ne!(rap_of(20), crate::RapKind::None);
        assert_eq!(rap_of(25), crate::RapKind::None);
        let mut nav = nav_with(FakeFactory {
            size: HD,
            ..FakeFactory::new(&src)
        });
        // Coin de l'image HD : hors d'une image 1280 × 720.
        let corner = Viewport::region_1to1(
            HD,
            Rect {
                x: 1600,
                y: 800,
                w: 64,
                h: 64,
            },
        );
        let f = nav.frame(22, corner, Some(HD), &never).unwrap();
        assert_eq!((f.pres_idx, oracle(&f.image), f.full), (22, Some(22), HD));
        // 27 : taille de la séquence donnée (HD) fausse pour elle. Depuis la session en cours
        // (après 22), puis depuis le RAP.
        for _ in 0..2 {
            let err = nav.frame(27, corner, Some(HD), &never).unwrap_err();
            assert!(
                matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::Unsupported),
                "{err:?}"
            );
            assert!(!nav.is_cached(27, &corner));
        }
        // Aucune image servie à sa place, et la navigation continue.
        let f = nav
            .frame(27, Viewport::fit(SMALL, SMALL), Some(SMALL), &never)
            .unwrap();
        assert_eq!(
            (f.pres_idx, oracle(&f.image), f.full),
            (27, Some(27), SMALL)
        );
        let f = nav.frame(23, corner, Some(HD), &never).unwrap();
        assert_eq!((f.pres_idx, oracle(&f.image)), (23, Some(23)));
    }

    /// Revue de la Tâche 4 : une demande proche ne convertit que sa cible et n'entre pas dans le
    /// cache (aucune éviction des images de la vue).
    #[test]
    fn near_request_converts_only_its_target_and_is_not_cached() {
        let src = FakeSource::closed_gops(4, 24, 2);
        let mut nav = nav(&src);
        get(&mut nav, 40);
        let converted = nav.stats().decoder.converted;
        let f = nav
            .request(30, small(), None, Purpose::Near, &never)
            .unwrap();
        assert_eq!(oracle(&f.image), Some(30));
        assert_eq!(nav.stats().decoder.converted, converted + 1);
        assert!(!nav.is_cached(30, &small()));
        assert!(nav.is_cached(40, &small()), "image de la vue évincée");
        // Servie depuis le cache si elle y est déjà (image de la vue).
        let hits = nav.stats().cache_hits;
        nav.request(40, small(), None, Purpose::Near, &never)
            .unwrap();
        assert_eq!(nav.stats().cache_hits, hits + 1);
    }

    /// Dette hors jalons : les événements non lus sont bornés ; les `CorruptAu` les plus anciens
    /// sont retirés et comptés dans un `Dropped` rendu en tête.
    #[test]
    fn pending_events_are_bounded() {
        let src = FakeSource::closed_gops(1, 1001, 0).with_corrupt((1..=1000).collect());
        let mut nav = nav(&src);
        assert!(matches!(
            nav.frame(1000, small(), None, &never),
            Err(FrameError::Decoder(_))
        ));
        let events = nav.take_events();
        assert_eq!(events.len(), MAX_PENDING_EVENTS + 1);
        assert_eq!(events[0], DecodeEvent::Dropped { count: 744 });
        assert!(matches!(
            events[1],
            DecodeEvent::CorruptAu {
                decode_idx: 745,
                ..
            }
        ));
        assert!(matches!(
            events[MAX_PENDING_EVENTS],
            DecodeEvent::CorruptAu {
                decode_idx: 1000,
                ..
            }
        ));
        assert_eq!(nav.take_events(), []);
    }

    #[test]
    fn empty_viewport_is_rejected_before_size_is_known() {
        let src = FakeSource::closed_gops(2, 24, 2);
        let mut nav = nav(&src);
        let empty_out = Viewport {
            out: Size { w: 0, h: 2 },
            ..small()
        };
        assert_eq!(
            nav.frame(10, empty_out, None, &never),
            Err(FrameError::Viewport(ViewportError::Empty))
        );
        assert_eq!(nav.stats().aus_sent, 0);
        assert_eq!(nav.frame_size(), None);
    }

    #[test]
    fn huge_config_values_do_not_panic() {
        let src = FakeSource::closed_gops(2, 24, 2);
        let cfg = NavConfig {
            cache_frames: 0,
            reorder_margin: u32::MAX,
            keep_ahead: u32::MAX,
            keep_behind: u32::MAX,
        };
        let f = FakeFactory::new(&src);
        let mut nav = Navigator::new(Arc::new(src), Arc::new(f), ModePref::Auto, cfg).unwrap();
        get(&mut nav, 40);
        get(&mut nav, 39);
        assert!(!nav.is_cached(39, &small()));
    }

    /// Navigation continue de 60 images ; le matériel tombe après 30 appels à `receive`.
    #[ma_trace::covers("PERF.HW.01")]
    #[test]
    fn gpu_error_mid_navigation_falls_back_without_losing_frame() {
        let src = FakeSource::closed_gops(4, 24, 2);
        let mut nav = nav_with(FakeFactory {
            hw_fail_after_receives: Some(30),
            ..FakeFactory::new(&src)
        });
        for p in 2..62 {
            get(&mut nav, p);
        }
        assert_eq!(nav.mode(), DecodeMode::Software);
        let falls: Vec<_> = nav
            .take_events()
            .into_iter()
            .filter(|e| matches!(e, DecodeEvent::FellBackToSoftware { .. }))
            .collect();
        assert_eq!(falls.len(), 1, "{falls:?}");
        assert!(matches!(
            &falls[0],
            DecodeEvent::FellBackToSoftware { reason, at_pres: Some(_) } if reason.contains("Gpu")
        ));
        // Le repli ne se reproduit pas.
        get(&mut nav, 5);
        assert_eq!(nav.take_events(), []);
    }

    /// Repli silencieux de `FFmpeg` (profil refusé par le GPU) : le décodeur ouvert avec un
    /// périphérique sort des images logicielles, sur un seul thread. Le navigateur le rouvre une
    /// seule fois en logiciel, sans `FellBackToSoftware` (le mode réel était déjà logiciel).
    #[test]
    fn silent_software_fallback_reopens_once_without_event() {
        let src = FakeSource::closed_gops(4, 24, 2);
        let mut nav = nav_with(FakeFactory {
            silent_sw: true,
            ..FakeFactory::new(&src)
        });
        assert_eq!(nav.mode(), DecodeMode::Unknown, "périphérique attaché");
        for p in 0..20 {
            get(&mut nav, p);
        }
        assert_eq!(nav.stats().software_reopens, 1);
        assert_eq!(nav.mode(), DecodeMode::Software);
        // Sauts en avant et en arrière : pas de seconde réouverture.
        get(&mut nav, 70);
        get(&mut nav, 5);
        assert_eq!(nav.stats().software_reopens, 1);
        let events = nav.take_events();
        assert!(
            events
                .iter()
                .all(|e| !matches!(e, DecodeEvent::FellBackToSoftware { .. })),
            "{events:?}"
        );
        // Sans repli silencieux, aucune réouverture.
        let mut plain = self::nav(&src);
        get(&mut plain, 3);
        assert_eq!(plain.stats().software_reopens, 0);
    }

    /// Pilote iHD (R18) : après une AU corrompue, `EIO` (`Gpu`) à chaque envoi jusqu'au RAP
    /// suivant. Ces erreurs sont des AU corrompues, sans repli ; le matériel reprend au RAP.
    #[test]
    fn gpu_error_after_corrupt_au_is_tolerated_until_next_rap() {
        let src = FakeSource::closed_gops(3, 24, 0).with_corrupt(HashSet::from([5]));
        let mut nav = nav_with(FakeFactory {
            eio_after_corrupt: true,
            ..FakeFactory::new(&src)
        });
        for p in 0..5 {
            get(&mut nav, p);
        }
        // Image du GOP abîmé : refusée en `InvalidData` ; les envois suivants passent le RAP 24.
        let err = nav.frame(20, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        for p in 24..30 {
            get(&mut nav, p);
        }
        assert_eq!(nav.mode(), DecodeMode::Hardware);
        let events = nav.take_events();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, DecodeEvent::CorruptAu { decode_idx: 6, .. })),
            "{events:?}"
        );
        assert!(
            events
                .iter()
                .all(|e| !matches!(e, DecodeEvent::FellBackToSoftware { .. })),
            "{events:?}"
        );
    }

    /// Images dont une référence est perdue : le matériel échoue (`EIO`) à chacune, jusqu'aux images de
    /// tête du RAP suivant comprises. Elles sont refusées, sans repli en logiciel ni renvoi de
    /// l'échec à l'image perdue.
    #[ma_trace::covers("LOST.UI.02")]
    #[test]
    fn gpu_error_after_a_lost_picture_is_tolerated() {
        let src = FakeSource::open_gops(4, 24, 2).with_start_lost(30);
        for latency in [0, 1, 4] {
            let mut nav = nav_with(FakeFactory {
                eio_after_corrupt: true,
                latency,
                ..FakeFactory::new(&src)
            });
            for p in 2..src.len() {
                let d = src.decode_idx_of(p).unwrap();
                match nav.frame(p, small(), None, &never) {
                    Ok(f) => {
                        assert_eq!(oracle(&f.image), Some(p));
                        assert!(!(30..48).contains(&d), "AU {d}");
                    }
                    Err(FrameError::NotDecodable { reason, .. }) => {
                        assert_eq!((d, reason), (30, NotDecodable::StartLost));
                    }
                    Err(FrameError::Decoder(e)) => {
                        assert_eq!(e.kind, DecodeErrorKind::InvalidData, "AU {d}");
                        assert!((31..51).contains(&d), "AU {d}");
                    }
                    Err(e) => panic!("AU {d} : {e}"),
                }
            }
            assert_eq!(nav.mode(), DecodeMode::Hardware);
            for e in nav.take_events() {
                assert!(
                    matches!(
                        e,
                        DecodeEvent::CorruptAu {
                            decode_idx: 31..51,
                            ..
                        } | DecodeEvent::Dropped { .. }
                    ),
                    "{e:?}"
                );
            }
        }
    }

    /// MPEG-2 : le décodeur garde une image de référence jusqu'à la suivante. Si celle-ci est perdue,
    /// il la rend après les B qui la suivent en présentation : elle n'a pas été sautée pour autant.
    #[ma_trace::covers("LOST.UI.02")]
    #[test]
    fn late_output_after_a_lost_picture_is_served() {
        // Décodage : I0 P3 B1 B2 P6 B4 B5 P9… ; P6 (décodage 4) est perdue.
        let src = FakeSource::closed_gops(3, 12, 2).with_start_lost(4);
        assert_eq!(src.entry(4).unwrap().pres_idx, 6);
        let mut keys: Vec<i64> = (0..src.len()).map(|d| src.entry(d).unwrap().pts).collect();
        keys[1] = src.entry(6).unwrap().pts + 1;
        for latency in [0, 1, 4] {
            let mut nav = nav_with(FakeFactory {
                output_key: Some(keys.clone()),
                latency,
                ..FakeFactory::new(&src)
            });
            for p in (0..src.len())
                .chain((0..src.len()).rev())
                .filter(|&p| p != 6)
            {
                get(&mut nav, p);
            }
            assert_eq!(nav.take_events(), []);
        }
    }

    /// Une vraie panne du GPU reste vue au point d'accès suivant.
    #[test]
    fn gpu_failure_after_a_lost_picture_falls_back() {
        let src = FakeSource::closed_gops(3, 24, 0).with_start_lost(5);
        let mut nav = nav_with(FakeFactory {
            hw_fail_on_send: Some(24),
            ..FakeFactory::new(&src)
        });
        for p in (0..5).chain(6..40) {
            get(&mut nav, p);
        }
        assert_eq!(nav.mode(), DecodeMode::Software);
        let events = nav.take_events();
        assert!(
            matches!(events[..], [DecodeEvent::FellBackToSoftware { .. }]),
            "{events:?}"
        );
    }

    /// Panne du GPU dans le GOP sain qui suit une perte : ses images ne dépendent de rien de perdu. Le
    /// repli est immédiat, et aucune n'est refusée ni dite corrompue.
    #[ma_trace::covers("LOST.UI.02")]
    #[test]
    fn gpu_failure_in_a_healthy_gop_after_a_loss_falls_back() {
        for src in [
            FakeSource::closed_gops(3, 24, 0).with_start_lost(5),
            FakeSource::recovery(3, 24, 4).with_start_lost(5),
        ] {
            let mut nav = nav_with(FakeFactory {
                hw_fail_on_send: Some(30),
                ..FakeFactory::new(&src)
            });
            for p in (0..5).chain(6..40) {
                get(&mut nav, p);
            }
            let events = nav.take_events();
            assert!(
                matches!(events[..], [DecodeEvent::FellBackToSoftware { .. }]),
                "{events:?}"
            );
        }
    }

    /// Images de la fenêtre d'une reprise : comme les images de tête, elles dépendent encore de la
    /// perte d'avant ; leur échec matériel est toléré, jusqu'à la fin de la fenêtre.
    #[test]
    fn gpu_error_in_a_recovery_window_is_tolerated() {
        let src = FakeSource::recovery(3, 24, 6).with_start_lost(5);
        let mut nav = nav_with(FakeFactory {
            eio_after_corrupt: true,
            ..FakeFactory::new(&src)
        });
        for p in 0..src.len() {
            let refused = (5..24).contains(&p) || (25..30).contains(&p);
            let got = nav.frame(p, small(), None, &never);
            // Le point de reprise lui-même se décode, avec ce qui lui manque.
            assert_eq!(got.is_err(), refused, "image {p} : {got:?}");
        }
        assert_eq!(nav.mode(), DecodeMode::Hardware);
    }

    /// Même cas, mais le RAP suivant échoue aussi (vraie panne du GPU) : l'erreur `Gpu` sur un RAP
    /// n'est plus tolérée, un seul repli logiciel a lieu, et l'image est servie.
    #[test]
    fn gpu_error_on_rap_after_corrupt_au_falls_back_once() {
        let src = FakeSource::closed_gops(3, 24, 0).with_corrupt(HashSet::from([5]));
        let mut nav = nav_with(FakeFactory {
            eio_after_corrupt: true,
            eio_on_next_rap: true,
            ..FakeFactory::new(&src)
        });
        for p in 0..5 {
            get(&mut nav, p);
        }
        let f = nav.frame(20, small(), None, &never).unwrap();
        assert_eq!(oracle(&f.image), Some(20));
        assert!(f.corrupt, "image du GOP de l'AU corrompue");
        get(&mut nav, 30);
        assert_eq!(nav.mode(), DecodeMode::Software);
        let events = nav.take_events();
        // L'erreur du RAP 24 n'est pas prise pour une AU corrompue : c'est elle qui fait basculer.
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, DecodeEvent::CorruptAu { decode_idx: 24, .. })),
            "{events:?}"
        );
        let falls: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, DecodeEvent::FellBackToSoftware { .. }))
            .collect();
        assert_eq!(falls.len(), 1, "{events:?}");
        assert!(
            matches!(falls[0], DecodeEvent::FellBackToSoftware { reason, .. } if reason.contains("EIO")),
            "{falls:?}"
        );
    }

    /// R18 : une image sortie après l'AU corrompue met fin à la tolérance ; une erreur `Gpu`
    /// d'envoi d'une AU qui n'est pas un RAP fait alors basculer, une seule fois.
    #[test]
    fn gpu_error_after_frame_output_falls_back() {
        let src = FakeSource::closed_gops(2, 24, 0).with_corrupt(HashSet::from([5]));
        let mut nav = nav_with(FakeFactory {
            hw_fail_on_send: Some(10),
            ..FakeFactory::new(&src)
        });
        // AU 5 corrompue, images 6 et suivantes sorties, puis `Gpu` à l'envoi de l'AU 10.
        let f = nav.frame(12, small(), None, &never).unwrap();
        assert_eq!(oracle(&f.image), Some(12));
        assert_eq!(nav.mode(), DecodeMode::Software);
        let events = nav.take_events();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, DecodeEvent::CorruptAu { decode_idx: 10, .. })),
            "{events:?}"
        );
        let falls = events
            .iter()
            .filter(|e| matches!(e, DecodeEvent::FellBackToSoftware { .. }))
            .count();
        assert_eq!(falls, 1, "{events:?}");
    }

    #[test]
    fn fallback_clears_cache_and_restarts_from_rap() {
        let src = FakeSource::closed_gops(4, 24, 0);
        let mut nav = nav_with(FakeFactory {
            hw_fail_after_receives: Some(14),
            ..FakeFactory::new(&src)
        });
        get(&mut nav, 3);
        assert!(nav.is_cached(3, &small()));
        // Le matériel tombe pendant cette demande ; l'image 3 était en cache avant le repli.
        get(&mut nav, 50);
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert!(!nav.is_cached(3, &small()), "cache vidé par le repli");
        assert_eq!(nav.take_events().len(), 1);
    }

    #[ma_trace::covers("PERF.HW.01")]
    #[test]
    fn unavailable_hw_opens_software() {
        let src = FakeSource::closed_gops(2, 24, 2);
        let mut nav = nav_with(FakeFactory {
            hw_available: false,
            ..FakeFactory::new(&src)
        });
        get(&mut nav, 2);
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert_eq!(nav.take_events(), []);
    }

    #[test]
    fn invalid_data_never_triggers_fallback() {
        // Viewport hors image (taille inconnue du navigateur) : `Unsupported` du décodeur matériel.
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut nav = nav(&src);
        let outside = Viewport {
            region: Rect {
                x: 5000,
                y: 0,
                w: 10,
                h: 10,
            },
            out: Size { w: 10, h: 10 },
        };
        let err = nav.frame(2, outside, None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::Unsupported),
            "{err:?}"
        );
        assert_eq!(nav.take_events(), []);
        assert_eq!(nav.mode(), DecodeMode::Hardware);

        // AU corrompue : `InvalidData`, signalée par `CorruptAu`, sans repli.
        let src = FakeSource::closed_gops(2, 24, 0).with_corrupt(HashSet::from([5]));
        let mut nav = nav_with(FakeFactory::new(&src));
        let err = nav.frame(5, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        let events = nav.take_events();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, DecodeEvent::CorruptAu { decode_idx: 5, .. })),
            "{events:?}"
        );
        assert!(
            events
                .iter()
                .all(|e| !matches!(e, DecodeEvent::FellBackToSoftware { .. })),
            "{events:?}"
        );
        assert_eq!(nav.mode(), DecodeMode::Hardware);
    }

    #[test]
    fn software_error_is_reported() {
        // Un décodeur logiciel qui échoue (`Internal`) n'a nulle part où se replier.
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut nav = patched_with(
            &src,
            Patched {
                wrong_au_once: Some(30),
                ..Patched::default()
            },
            ModePref::SoftwareOnly,
        );
        let err = nav.frame(35, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::Internal),
            "{err:?}"
        );
        assert_eq!(nav.take_events(), []);
        assert_eq!(nav.mode(), DecodeMode::Software);
    }

    #[test]
    fn fallback_happens_once_and_second_error_is_reported() {
        // L'AU 30 est toujours fausse : `Internal` sur le matériel (repli), puis `Internal` sur le
        // décodeur logiciel. La seconde erreur remonte, sans second repli.
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut nav = patched(
            &src,
            Patched {
                wrong_au_always: Some(30),
                ..Patched::default()
            },
        );
        get(&mut nav, 5); // mode matériel connu
        let err = nav.frame(35, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::Internal),
            "{err:?}"
        );
        assert_eq!(nav.mode(), DecodeMode::Software);
        let falls = nav
            .take_events()
            .into_iter()
            .filter(|e| matches!(e, DecodeEvent::FellBackToSoftware { .. }))
            .count();
        assert_eq!(falls, 1, "un seul repli");
        // Une demande ultérieure qui ne touche pas l'AU fautive est servie en logiciel, sans repli.
        get(&mut nav, 3);
        assert_eq!(nav.take_events(), []);

        // Mode jamais confirmé par une image : le décodeur logiciel rouvert est `Software` dès
        // l'ouverture, et la garde `fell_back` empêche de toute façon un second repli.
        let mut nav = patched(
            &src,
            Patched {
                wrong_au_always: Some(0),
                ..Patched::default()
            },
        );
        let err = nav.frame(3, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::Internal),
            "{err:?}"
        );
        assert_eq!(nav.mode(), DecodeMode::Software);
        // La demande suivante échoue encore : l'erreur remonte, sans second repli.
        assert!(nav.frame(3, small(), None, &never).is_err());
        let events = nav.take_events();
        assert_eq!(events.len(), 1, "un seul repli : {events:?}");
    }

    #[test]
    fn fallback_then_single_internal_error_is_recovered() {
        // Une AU fausse une seule fois : le repli a lieu, la nouvelle tentative réussit.
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut nav = patched(
            &src,
            Patched {
                wrong_au_once: Some(30),
                ..Patched::default()
            },
        );
        get(&mut nav, 5);
        get(&mut nav, 35);
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert_eq!(nav.take_events().len(), 1);
    }

    #[test]
    fn unknown_mode_error_with_auto_falls_back_but_not_software_only() {
        // Aucune image sortie : mode `Unknown`. `Auto` suppose le matériel ; `SoftwareOnly` jamais.
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut nav = patched(
            &src,
            Patched {
                wrong_au_once: Some(0),
                ..Patched::default()
            },
        );
        assert_eq!(nav.mode(), DecodeMode::Unknown);
        get(&mut nav, 3);
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert_eq!(nav.take_events().len(), 1);

        let mut nav = patched_with(
            &src,
            Patched {
                wrong_au_once: Some(0),
                ..Patched::default()
            },
            ModePref::SoftwareOnly,
        );
        assert!(nav.frame(3, small(), None, &never).is_err());
        assert_eq!(nav.take_events(), []);
    }

    #[test]
    fn probe_size_falls_back_too() {
        let src = FakeSource::closed_gops(4, 24, 2);
        let mut nav = nav_with(FakeFactory {
            hw_fail_after_receives: Some(0),
            ..FakeFactory::new(&src)
        });
        assert_eq!(nav.probe_size(&never), Ok(FAKE_SIZE));
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert_eq!(nav.take_events().len(), 1);
    }

    #[test]
    fn gpu_failure_during_prefetch_falls_back_once() {
        // Le matériel tombe pendant un préchargement alors qu'une demande explicite est déjà en
        // attente (le `cancel` du préchargement est vrai) : le repli a lieu une seule fois, le
        // préchargement est préempté, et la demande explicite est ensuite servie en logiciel.
        let src = FakeSource::closed_gops(4, 24, 2);
        let mut nav = nav_with(FakeFactory {
            hw_fail_after_receives: Some(0),
            ..FakeFactory::new(&src)
        });
        let pending = || true;
        assert_eq!(
            nav.prefetch_frame(10, small(), Direction::Forward, &pending),
            Err(FrameError::Preempted)
        );
        // Aucune image n'est sortie, mais le décodeur rouvert est logiciel dès l'ouverture.
        assert_eq!(nav.mode(), DecodeMode::Software);
        let events = nav.take_events();
        assert!(
            matches!(events.as_slice(), [DecodeEvent::FellBackToSoftware { reason, .. }] if reason.contains("Gpu")),
            "{events:?}"
        );
        // La demande explicite en attente est servie par le décodeur logiciel.
        get(&mut nav, 50);
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert_eq!(nav.take_events(), []);
    }

    #[ma_trace::covers("NAV.ORACLE.04")]
    #[test]
    fn bla_leading_frames_not_decodable() {
        let src = FakeSource::broken_link_gops(3, 8, 2);
        let pres_of = |d| src.entry(d).unwrap().pres_idx;
        let mut nav = nav(&src);
        // B précédant le BLA (décodage 9 et 10) : lien rompu, pas de repli sur le RAP précédent.
        for d in [9, 10] {
            assert_eq!(
                nav.frame(pres_of(d), small(), None, &never),
                Err(FrameError::NotDecodable {
                    pres_idx: pres_of(d),
                    reason: NotDecodable::BrokenLink,
                })
            );
        }
        // Le BLA lui-même et les images qui le suivent sont décodables.
        get(&mut nav, pres_of(8));
        get(&mut nav, pres_of(12));
        assert_eq!(nav.mode(), DecodeMode::Hardware);
        assert_eq!(nav.take_events(), []);
    }

    #[test]
    fn prefetch_falls_back_too() {
        let src = FakeSource::closed_gops(4, 24, 2);
        let mut nav = nav_with(FakeFactory {
            hw_fail_after_receives: Some(0),
            ..FakeFactory::new(&src)
        });
        let f = nav
            .prefetch_frame(10, small(), Direction::Forward, &never)
            .unwrap();
        assert_eq!(oracle(&f.image), Some(10));
        assert_eq!(nav.mode(), DecodeMode::Software);
        assert_eq!(nav.take_events().len(), 1);
    }

    #[test]
    fn decoder_error_abandons_session_and_restarts_from_rap() {
        // AU 30 remplacée une seule fois : le décodeur logiciel répond `Internal` pendant la demande 35
        // (en matériel, ce serait un repli).
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut reference = nav(&src);
        get(&mut reference, 35);
        let fresh = reference.stats().aus_sent;

        let mut nav = patched_with(
            &src,
            Patched {
                wrong_au_once: Some(30),
                ..Patched::default()
            },
            ModePref::SoftwareOnly,
        );
        let err = nav.frame(35, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::Internal),
            "{err:?}"
        );
        // AU du RAP de la cible (plan de décodage) jusqu'à l'AU 30 incluse.
        let to_wrong_au = u64::from(30 - crate::start_for(&src, 30).unwrap() + 1);
        assert_eq!(nav.stats().aus_sent, to_wrong_au);
        // Le décodage en cours est abandonné : la demande suivante repart de l'IDR 24 et renvoie
        // l'AU 30, au lieu de continuer à l'AU 31.
        let before = nav.stats().aus_sent;
        get(&mut nav, 35);
        assert_eq!(nav.stats().aus_sent - before, fresh);
    }

    #[test]
    fn probe_and_first_frame_survive_a_corrupt_first_rap() {
        let src = FakeSource::closed_gops(3, 60, 0).with_corrupt(HashSet::from([0]));
        let factory = FakeFactory {
            latency: 0,
            ..FakeFactory::new(&src)
        };
        let cfg = NavConfig {
            reorder_margin: 2,
            keep_ahead: 0,
            ..NavConfig::default()
        };
        let open = || {
            Navigator::new(
                Arc::new(src.clone()),
                Arc::new(factory.clone()),
                ModePref::Auto,
                cfg,
            )
            .unwrap()
        };
        // Sans sondage : la taille est apprise sur l'image demandée.
        let mut nav = open();
        get(&mut nav, 100);
        assert_eq!(nav.frame_size(), Some(FAKE_SIZE));
        assert_eq!(nav.probe_size(&never), Ok(FAKE_SIZE));
        // Le sondage passe au RAP suivant quand le premier est corrompu.
        let mut nav = open();
        assert_eq!(nav.probe_size(&never), Ok(FAKE_SIZE));
        assert!(matches!(
            nav.take_events()[..],
            [DecodeEvent::CorruptAu { decode_idx: 0, .. }]
        ));
        // Préemption : remontée telle quelle, sans essayer d'autre RAP.
        let mut nav = open();
        let always = || true;
        assert_eq!(nav.probe_size(&always), Err(FrameError::Preempted));
        assert_eq!(nav.stats().aus_sent, 0);
    }

    #[test]
    fn probe_gives_up_after_eight_raps() {
        let corrupt: HashSet<u32> = (0..10).map(|g| g * 4).collect();
        let src = FakeSource::closed_gops(10, 4, 0).with_corrupt(corrupt);
        let factory = FakeFactory {
            latency: 0,
            ..FakeFactory::new(&src)
        };
        // Sans fenêtre avant, les images corrompues qui suivent chaque RAP ne sont pas converties.
        let cfg = NavConfig {
            keep_ahead: 0,
            ..NavConfig::default()
        };
        let mut nav = Navigator::new(
            Arc::new(src.clone()),
            Arc::new(factory),
            ModePref::Auto,
            cfg,
        )
        .unwrap();
        let err = nav.probe_size(&never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        assert_eq!(nav.frame_size(), None);
        let raps: Vec<u32> = nav
            .take_events()
            .iter()
            .filter_map(|e| match e {
                DecodeEvent::CorruptAu { decode_idx, .. } => Some(*decode_idx),
                DecodeEvent::FellBackToSoftware { .. } | DecodeEvent::Dropped { .. } => None,
            })
            .collect();
        assert_eq!(raps, (0..8).map(|g| g * 4).collect::<Vec<_>>());
    }

    #[test]
    fn prefetch_does_not_change_foreground_direction() {
        let src = FakeSource::closed_gops(3, 60, 2);
        let mut nav = nav(&src);
        get(&mut nav, 100);
        for p in 101..=108 {
            let f = nav
                .prefetch_frame(p, small(), Direction::Forward, &never)
                .unwrap();
            assert_eq!(oracle(&f.image), Some(p));
        }
        // Pas arrière de premier plan : le GOP 60..119 est décodé une fois, jusqu'à 99.
        let before = nav.stats().aus_sent;
        get(&mut nav, 99);
        let sent = nav.stats().aus_sent - before;
        assert!(sent <= 40 + 4, "{sent} AU pour décoder 60..=99");
        let (sent, hits) = (nav.stats().aus_sent, nav.stats().cache_hits);
        get(&mut nav, 98);
        assert_eq!(nav.stats().aus_sent, sent);
        assert_eq!(nav.stats().cache_hits, hits + 1);
        // Préchargement en arrière : fenêtre arrière, sans dernière demande de premier plan.
        let mut nav = self::nav(&src);
        nav.prefetch_frame(150, small(), Direction::Backward, &never)
            .unwrap();
        assert!(nav.is_cached(150 - NavConfig::default().keep_behind, &small()));
        assert_eq!(
            nav.prefetch_frame(500, small(), Direction::Forward, &never),
            Err(FrameError::OutOfRange {
                pres_idx: 500,
                len: 180
            })
        );
    }

    /// GOP fermés hiérarchiques de 9 images (réordonnancement de profondeur 3), sans fichier
    /// incrusté : présentation dans l'ordre de décodage I0 P8 B4 B2 B1 B3 B6 B5 B7.
    fn hierarchical(gops: u32) -> FakeSource {
        let pattern = [0, 8, 4, 2, 1, 3, 6, 5, 7];
        let entries = (0..gops)
            .flat_map(|g| pattern.iter().map(move |&p| (g, g * 9 + p)))
            .zip(0..)
            .map(|((g, pres_idx), decode_idx)| FrameEntry {
                decode_idx,
                pres_idx,
                pts: i64::from(pres_idx) * crate::fake::PTS_STEP,
                picture: crate::PictureType::B,
                rap: if decode_idx == g * 9 {
                    crate::RapKind::Idr
                } else {
                    crate::RapKind::None
                },
                leading: crate::Leading::None,
                start_lost: false,
            })
            .collect();
        FakeSource::from_entries(crate::Codec::H264, entries)
    }

    #[test]
    fn no_au_is_sent_after_eof() {
        // Marge nulle, latence nulle : l'image 7 (AU 8) ne sort qu'au vidage, après `send_eof`,
        // et l'image 8 reste dans le décodeur. L'image 12 exige l'AU 9, jamais envoyée : la session
        // vidée n'est pas réutilisable, la demande repart de l'IDR 9.
        let src = hierarchical(3);
        // Décodeur vidé qui réclame encore des données (`NeedInput` au lieu de `Drained`) : sans
        // garde, le navigateur lui enverrait une AU après `send_eof`.
        let factory = FakeFactory {
            latency: 0,
            need_input_after_eof: true,
            ..FakeFactory::new(&src)
        };
        let cfg = NavConfig {
            reorder_margin: 0,
            ..NavConfig::default()
        };
        let mut nav = Navigator::new(
            Arc::new(src.clone()),
            Arc::new(factory),
            ModePref::Auto,
            cfg,
        )
        .unwrap();
        get(&mut nav, 7);
        let mode = nav.mode();
        assert_eq!(nav.take_events(), []);
        get(&mut nav, 12);
        for p in 13..src.len() {
            get(&mut nav, p);
        }
        // Une AU envoyée après `send_eof` ferait échouer le faux décodeur (erreur interne) : le
        // navigateur changerait alors de décodeur en le signalant. Deux gardes redondantes
        // l'empêchent (session vidée non reprise par `attempt`, aucun envoi après `send_eof` dans
        // `run`) : le test échoue si les deux sont retirées, pas forcément si une seule l'est.
        assert_eq!(nav.take_events(), []);
        assert_eq!(nav.mode(), mode);
    }

    /// Image jetée sans erreur par le décodeur pendant un décodage poursuivi : un seul nouvel
    /// essai, depuis le RAP (branche « poursuivi, absente »), puis un seul `CorruptAu` (image
    /// sautée) après ce nouvel essai, et `InvalidData` ; la suite reste lisible.
    #[test]
    fn frame_silently_dropped_is_retried_once_from_the_rap() {
        let src = FakeSource::closed_gops(1, 24, 0);
        let mut nav = nav_with(FakeFactory {
            silent_drop: HashSet::from([10]),
            ..FakeFactory::new(&src)
        });
        for p in 5..10 {
            get(&mut nav, p);
        }
        let sent = nav.stats().aus_sent;
        let err = nav.frame(10, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e)
                if e.kind == DecodeErrorKind::InvalidData && e.detail.contains("sautée")),
            "{err:?}"
        );
        // Décodage poursuivi (AU 10 et suivantes), puis nouvel essai depuis l'IDR 0 : l'image
        // sautée n'est signalée qu'après ce nouvel essai, et une seule fois.
        assert!(nav.stats().aus_sent - sent > 11, "{:?}", nav.stats());
        assert_eq!(skipped_events(&mut nav), [10]);
        get(&mut nav, 11);
        assert_eq!(nav.take_events(), []);
    }

    /// `decode_idx` des `CorruptAu` en attente (et aucun autre événement).
    fn skipped_events(nav: &mut Navigator) -> Vec<u32> {
        nav.take_events()
            .into_iter()
            .map(|e| match e {
                DecodeEvent::CorruptAu { decode_idx, detail } => {
                    assert!(detail.contains("sautée"), "{detail}");
                    decode_idx
                }
                other => panic!("événement inattendu : {other:?}"),
            })
            .collect()
    }

    /// Navigateur sur `src` dont le décodeur avale sans erreur ni image les AU `dropped`, en
    /// logiciel ou en matériel (VA-API simulé).
    fn dropping_nav(src: &FakeSource, dropped: &[u32], latency: u32, pref: ModePref) -> Navigator {
        let factory = FakeFactory {
            silent_drop: dropped.iter().copied().collect(),
            latency,
            ..FakeFactory::new(src)
        };
        Navigator::new(
            Arc::new(src.clone()),
            Arc::new(factory),
            pref,
            NavConfig::default(),
        )
        .unwrap()
    }

    /// Comme `FFmpeg` 8 sur une P HEVC dont l'en-tête de tranche est mis à zéro : le décodeur
    /// accepte l'AU sans erreur et n'en sort aucune image, mais sort les suivantes. L'AU est
    /// signalée corrompue (`CorruptAu`), son image refusée, et le reste du GOP et le GOP suivant
    /// sont servis, avec des B réordonnées, en logiciel comme en matériel.
    #[test]
    fn au_skipped_by_the_decoder_is_reported_corrupt() {
        let src = FakeSource::closed_gops(2, 24, 2);
        // P au milieu du premier GOP, suivie en décodage des B qui la précèdent.
        let bad = (8..src.len())
            .find(|&d| src.entry(d).unwrap().picture == crate::PictureType::P)
            .unwrap();
        let bad_pres = src.entry(bad).unwrap().pres_idx;
        assert!(bad_pres > 8 && bad_pres < 20, "{bad_pres}");
        for pref in [ModePref::Auto, ModePref::SoftwareOnly] {
            for latency in [0, 1, 4] {
                let ctx = format!("{pref:?}, latence {latency}");
                let mut nav = dropping_nav(&src, &[bad], latency, pref);
                for p in 0..bad_pres {
                    get(&mut nav, p);
                }
                assert_eq!(skipped_events(&mut nav), [] as [u32; 0], "{ctx}");
                let mode = match pref {
                    ModePref::Auto => DecodeMode::Hardware,
                    ModePref::SoftwareOnly => DecodeMode::Software,
                };
                assert_eq!(nav.mode(), mode, "{ctx}");
                let err = nav.frame(bad_pres, small(), None, &never).unwrap_err();
                assert!(
                    matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
                    "{ctx} : {err:?}"
                );
                assert_eq!(skipped_events(&mut nav), [bad], "{ctx}");
                for p in bad_pres + 1..src.len() {
                    get(&mut nav, p);
                }
                assert_eq!(nav.take_events(), [], "{ctx}");
                // Saut direct sur l'image sautée, depuis un navigateur neuf : même signalement.
                let mut nav = dropping_nav(&src, &[bad], latency, pref);
                assert!(nav.frame(bad_pres, small(), None, &never).is_err(), "{ctx}");
                assert_eq!(skipped_events(&mut nav), [bad], "{ctx}");
                get(&mut nav, 25);
                assert_eq!(nav.take_events(), [], "{ctx}");
            }
        }
    }

    /// Dernière image (en présentation) sautée : rien ne sort au-delà d'elle, mais le vidage
    /// complet du décodeur (après `send_eof`) prouve qu'elle ne sortira plus.
    #[test]
    fn last_frame_skipped_by_the_decoder_is_reported_after_drain() {
        let src = FakeSource::closed_gops(1, 24, 2);
        let last = src.len() - 1;
        let bad = src.decode_idx_of(last).unwrap();
        let mut nav = dropping_nav(&src, &[bad], 1, ModePref::Auto);
        assert!(nav.frame(last, small(), None, &never).is_err());
        assert_eq!(skipped_events(&mut nav), [bad]);
        get(&mut nav, last - 1);
        assert_eq!(nav.take_events(), []);
    }

    /// Ordre de décodage (ES brut) : l'image sautée est signalée après le vidage, quand des AU
    /// envoyées après elle sont sorties.
    #[test]
    fn decode_order_au_skipped_by_the_decoder_is_reported_corrupt() {
        let (src, keys) = in_decode_order(&FakeSource::closed_gops(2, 24, 2));
        let bad = 7;
        let factory = FakeFactory {
            silent_drop: HashSet::from([bad]),
            output_key: Some(keys),
            ..FakeFactory::new(&src)
        };
        let mut nav = nav_with(factory);
        for d in 0..bad {
            get(&mut nav, d);
        }
        assert!(nav.frame(bad, small(), None, &never).is_err());
        assert_eq!(skipped_events(&mut nav), [bad]);
        for d in bad + 1..src.len() {
            get(&mut nav, d);
        }
        assert_eq!(nav.take_events(), []);
    }

    /// Pas de faux positif : sur des flux sains (B réordonnées, GOP ouverts et leurs RASL, liens
    /// rompus, recovery points, réordonnancement hiérarchique, ordre de décodage), parcourus par
    /// sauts, pas en avant, pas en arrière et jusqu'au vidage final, en logiciel et en matériel,
    /// aucun `CorruptAu` n'est émis. Les images que le décodeur ne sort pas légitimement (RASL
    /// d'un CRA de départ, tête d'un BLA) ne sont pas signalées.
    #[test]
    fn healthy_streams_report_no_skipped_au() {
        let presentation = [
            FakeSource::closed_gops(4, 24, 2),
            FakeSource::open_gops(4, 24, 2),
            FakeSource::open_gops(4, 24, 3).with_radl(),
            FakeSource::broken_link_gops(4, 24, 2),
            FakeSource::recovery(4, 24, 6),
            hierarchical(6),
        ];
        for base in presentation {
            let (decode, keys) = in_decode_order(&base);
            for (src, keys) in [(base, None), (decode, Some(keys))] {
                for pref in [ModePref::Auto, ModePref::SoftwareOnly] {
                    for latency in [0, 1, 4] {
                        let factory = FakeFactory {
                            latency,
                            output_key: keys.clone(),
                            ..FakeFactory::new(&src)
                        };
                        let new_nav = || {
                            Navigator::new(
                                Arc::new(src.clone()),
                                Arc::new(factory.clone()),
                                pref,
                                NavConfig::default(),
                            )
                            .unwrap()
                        };
                        let ctx = format!("{:?} {pref:?} latence {latency}", src.pts_order());
                        let decodable: Vec<u32> = (0..src.len())
                            .filter(|&p| start_for(&src, src.decode_idx_of(p).unwrap()).is_ok())
                            .collect();
                        let mut nav = new_nav();
                        let mut rng = Lcg(0x5C1D);
                        for _ in 0..40 {
                            let p = decodable
                                [rng.below(u32::try_from(decodable.len()).unwrap()) as usize];
                            get_maybe_preempted(&mut nav, &mut rng, p);
                        }
                        for &p in &decodable {
                            get(&mut nav, p);
                        }
                        for &p in decodable.iter().rev() {
                            get(&mut nav, p);
                        }
                        assert_eq!(nav.take_events(), [], "{ctx}");
                        // Chaque image seule, sur un navigateur neuf : saut depuis le RAP, et
                        // vidage pour les dernières.
                        for &p in &decodable {
                            let mut nav = new_nav();
                            get(&mut nav, p);
                            assert_eq!(nav.take_events(), [], "{ctx} : image {p}");
                        }
                    }
                }
            }
        }
    }

    // ------------------------------------------------ changement de codec (nouvel init, Period)

    /// 1re image (décodage et présentation) de la partie HEVC de [`two_codecs`].
    const CHANGE: u32 = 24;

    /// Deux GOP fermés de 12 images en H.264, puis deux en HEVC.
    fn two_codecs() -> FakeSource {
        FakeSource::closed_gops(4, 12, 2).with_codec_change(CHANGE, crate::Codec::Hevc)
    }

    fn opened(f: &FakeFactory) -> Vec<(crate::Codec, ModePref)> {
        f.log.lock().unwrap().opened.clone()
    }

    /// AU reçues par les décodeurs depuis le dernier appel.
    fn sent(f: &FakeFactory) -> Vec<u32> {
        std::mem::take(&mut f.log.lock().unwrap().sent)
    }

    const H264: crate::Codec = crate::Codec::H264;
    const HEVC: crate::Codec = crate::Codec::Hevc;

    #[ma_trace::covers("DASH.PERIOD.01")]
    #[test]
    fn reopens_at_codec_change() {
        for latency in [0, 1, 4] {
            let f = FakeFactory {
                latency,
                ..FakeFactory::new(&two_codecs())
            };
            let mut nav = nav_with(f.clone());
            for p in 0..48 {
                assert!(!get(&mut nav, p).corrupt);
            }
            assert_eq!(opened(&f), [(H264, ModePref::Auto), (HEVC, ModePref::Auto)]);
            assert_eq!(nav.take_events(), []);
            // Chaque AU envoyée une fois : la suite de la nouvelle partie poursuit sa session.
            assert_eq!(sent(&f), (0..48).collect::<Vec<_>>());
        }
    }

    #[ma_trace::covers("DASH.PERIOD.01")]
    #[test]
    fn last_frames_before_change_are_served() {
        for latency in [0, 1, 4] {
            for p in CHANGE - 6..CHANGE {
                let f = FakeFactory {
                    latency,
                    ..FakeFactory::new(&two_codecs())
                };
                let mut nav = nav_with(f.clone());
                get(&mut nav, p);
                // La suite de l'ancienne partie poursuit la même session, jusqu'au vidage.
                for q in p..CHANGE {
                    get(&mut nav, q);
                }
                let got = sent(&f);
                assert!(got.iter().all(|&d| d < CHANGE), "{got:?}");
                assert_eq!(got.iter().collect::<HashSet<_>>().len(), got.len());
                assert_eq!(opened(&f), [(H264, ModePref::Auto)]);
                assert_eq!(nav.take_events(), []);
            }
        }
    }

    #[ma_trace::covers("DASH.PERIOD.01")]
    #[test]
    fn seek_after_change_sends_no_old_au() {
        for p in [CHANGE, CHANGE + 1, 40] {
            let f = FakeFactory::new(&two_codecs());
            let mut nav = nav_with(f.clone());
            get(&mut nav, p);
            let got = sent(&f);
            assert!(got.iter().all(|&d| d >= CHANGE), "image {p} : {got:?}");
        }
    }

    #[ma_trace::covers("DASH.PERIOD.01")]
    #[test]
    fn step_back_across_change() {
        for cache_frames in [48, 0] {
            let f = FakeFactory::new(&two_codecs());
            let mut nav = Navigator::new(
                Arc::new(f.source.clone()),
                Arc::new(f.clone()),
                ModePref::Auto,
                NavConfig {
                    cache_frames,
                    ..NavConfig::default()
                },
            )
            .unwrap();
            for p in [25, 24, 23, 22, 23, 24, 25, 24, 23] {
                assert!(!get(&mut nav, p).corrupt);
            }
            assert_eq!(nav.take_events(), []);
        }
    }

    /// Sauts au hasard, avec préemptions, dans une source qui change trois fois de codec.
    #[test]
    fn random_walk_across_changes() {
        let src = FakeSource::closed_gops(4, 6, 1)
            .with_codec_change(6, HEVC)
            .with_codec_change(12, H264)
            .with_codec_change(18, crate::Codec::Mpeg2);
        let mut nav = nav(&src);
        let mut rng = Lcg(0xC0DEC);
        for _ in 0..200 {
            let p = rng.below(24);
            assert!(!get_maybe_preempted(&mut nav, &mut rng, p).corrupt);
        }
        assert_eq!(nav.take_events(), []);
    }

    /// Horloge qui repart de 0 au changement (Period DASH) : mêmes PTS de part et d'autre, chaque
    /// image rendue est la bonne.
    #[test]
    fn clock_restart_at_codec_change() {
        let base = FakeSource::closed_gops(4, 12, 2);
        let entries: Vec<FrameEntry> = (0..base.len())
            .map(|d| {
                let e = base.entry(d).unwrap();
                FrameEntry {
                    pts: i64::from(e.pres_idx % CHANGE) * crate::fake::PTS_STEP,
                    ..e
                }
            })
            .collect();
        let keys = entries.iter().map(|e| i64::from(e.pres_idx)).collect();
        let src = FakeSource::from_entries(H264, entries).with_codec_change(CHANGE, HEVC);
        let mut nav = nav_with(FakeFactory {
            output_key: Some(keys),
            ..FakeFactory::new(&src)
        });
        for p in (0..48).chain((0..48).rev()).chain([20, 26, 2, 46, 23, 24]) {
            get(&mut nav, p);
        }
        assert_eq!(nav.take_events(), []);
    }

    #[ma_trace::covers("DASH.PERIOD.01")]
    #[test]
    fn fallback_reopens_current_codec() {
        // Panne du GPU dans la nouvelle partie : logiciel, dans son codec, puis gardé partout.
        let f = FakeFactory {
            hw_fail_on_send: Some(CHANGE + 2),
            ..FakeFactory::new(&two_codecs())
        };
        let mut nav = nav_with(f.clone());
        for p in [5, 30, 5, 30] {
            get(&mut nav, p);
        }
        let sw = ModePref::SoftwareOnly;
        assert_eq!(
            opened(&f),
            [
                (H264, ModePref::Auto),
                (HEVC, ModePref::Auto),
                (HEVC, sw),
                (H264, sw)
            ],
            "la dernière demande vient du cache"
        );
        let events = nav.take_events();
        assert!(
            matches!(
                events[..],
                [DecodeEvent::FellBackToSoftware {
                    at_pres: Some(30),
                    ..
                }]
            ),
            "{events:?}"
        );

        // Repli silencieux : de même, compté une fois.
        let f = FakeFactory {
            silent_sw: true,
            ..FakeFactory::new(&two_codecs())
        };
        let mut nav = nav_with(f.clone());
        for p in [30, 5] {
            get(&mut nav, p);
        }
        assert_eq!(
            opened(&f),
            [
                (H264, ModePref::Auto),
                (HEVC, ModePref::Auto),
                (HEVC, sw),
                (H264, sw)
            ]
        );
        assert_eq!(nav.stats().software_reopens, 1);
        assert_eq!(nav.take_events(), []);
    }

    #[ma_trace::covers("DASH.PERIOD.01")]
    #[test]
    fn unsupported_second_codec_keeps_first() {
        let f = FakeFactory {
            unsupported: Some(HEVC),
            ..FakeFactory::new(&two_codecs())
        };
        let mut nav = nav_with(f.clone());
        get(&mut nav, 23);
        for p in [24, 30, 47] {
            let r = nav.frame(p, small(), None, &never);
            assert!(
                matches!(&r, Err(FrameError::Decoder(e)) if e.kind == DecodeErrorKind::Unsupported),
                "image {p} : {r:?}"
            );
        }
        get(&mut nav, 23);
        get(&mut nav, 2);
        assert_eq!(nav.frame_size(), Some(FAKE_SIZE));
        assert_eq!(opened(&f), [(H264, ModePref::Auto)]);
        assert_eq!(nav.take_events(), []);
        // Le 1er codec refusé : l'ouverture échoue, comme pour un fichier d'un seul codec.
        let f = FakeFactory {
            unsupported: Some(H264),
            ..FakeFactory::new(&two_codecs())
        };
        let r = Navigator::new(
            Arc::new(f.source.clone()),
            Arc::new(f),
            ModePref::Auto,
            NavConfig::default(),
        );
        assert!(matches!(r, Err(e) if e.kind == DecodeErrorKind::Unsupported));
    }

    /// La taille repart avec le décodeur : un viewport de la nouvelle partie n'est pas jugé contre
    /// la taille de l'ancienne.
    #[test]
    fn size_restarts_with_the_decoder() {
        let big = Size { w: 1920, h: 1080 };
        let mut nav = nav(&two_codecs().with_size_change(CHANGE, big));
        get(&mut nav, 23);
        let vp = Viewport::region_1to1(
            big,
            Rect {
                x: 1600,
                y: 900,
                w: 64,
                h: 36,
            },
        );
        let f = nav.frame(CHANGE, vp, None, &never).unwrap();
        assert_eq!((f.full, oracle(&f.image)), (big, Some(CHANGE)));
        assert_eq!(nav.frame_size(), Some(big));
        assert!(matches!(
            nav.frame(CHANGE - 1, vp, None, &never),
            Err(FrameError::Decoder(_))
        ));
    }

    #[test]
    fn navigator_can_move_to_a_worker_thread() {
        fn assert_send<T: Send>() {}
        assert_send::<Navigator>();
    }

    #[test]
    fn no_decodable_frame_reports_the_requested_one() {
        let no_rap = FakeSource::starting_mid_gop(0, 24, 2, 5);
        assert_eq!(
            nav(&no_rap).frame(3, small(), None, &never),
            Err(FrameError::NotDecodable {
                pres_idx: 3,
                reason: NotDecodable::BeforeFirstRap
            })
        );
    }

    #[test]
    fn unsupported_codec_fails_at_open() {
        let src = FakeSource::closed_gops(1, 4, 0);
        let other = FakeSource::open_gops(1, 4, 0);
        let r = Navigator::new(
            Arc::new(src),
            Arc::new(FakeFactory::new(&other)),
            ModePref::SoftwareOnly,
            NavConfig::default(),
        );
        assert!(matches!(r, Err(e) if e.kind == DecodeErrorKind::Unsupported));
    }

    /// Source qui ment : une AU illisible, une image présentée à tort comme un IDR, ou une AU
    /// remplacée une fois par la suivante (le décodeur y voit un pts incohérent : `Internal`).
    #[derive(Default)]
    struct Patched {
        inner: Option<FakeSource>,
        fail_read: Option<u32>,
        fake_idr: Option<u32>,
        wrong_au_once: Option<u32>,
        wrong_au_done: AtomicBool,
        /// Comme `wrong_au_once`, mais à chaque lecture (le décodeur logiciel échoue aussi).
        wrong_au_always: Option<u32>,
    }

    impl Patched {
        fn inner(&self) -> &FakeSource {
            self.inner.as_ref().unwrap()
        }
    }

    impl AuSource for Patched {
        fn codec(&self) -> crate::Codec {
            self.inner().codec()
        }
        fn codec_at(&self, decode_idx: u32) -> crate::Codec {
            self.inner().codec_at(decode_idx)
        }
        fn len(&self) -> u32 {
            self.inner().len()
        }
        fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
            let mut e = self.inner().entry(decode_idx)?;
            if self.fake_idr == Some(decode_idx) {
                e.rap = crate::RapKind::Idr;
            }
            Some(e)
        }
        fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
            self.inner().decode_idx_of(pres_idx)
        }
        fn pts_order(&self) -> PtsOrder {
            self.inner().pts_order()
        }
        fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
            if self.fail_read == Some(decode_idx) {
                return Err(AuReadError::Modified);
            }
            if self.wrong_au_always == Some(decode_idx) {
                return self.inner().read_au(decode_idx + 1, buf);
            }
            if self.wrong_au_once == Some(decode_idx) && !self.wrong_au_done.swap(true, SeqCst) {
                return self.inner().read_au(decode_idx + 1, buf);
            }
            self.inner().read_au(decode_idx, buf)
        }
    }

    fn patched(src: &FakeSource, patch: Patched) -> Navigator {
        patched_with(src, patch, ModePref::Auto)
    }

    fn patched_with(src: &FakeSource, patch: Patched, pref: ModePref) -> Navigator {
        let patched = Patched {
            inner: Some(src.clone()),
            ..patch
        };
        Navigator::new(
            Arc::new(patched),
            Arc::new(FakeFactory::new(src)),
            pref,
            NavConfig::default(),
        )
        .unwrap()
    }

    #[test]
    fn io_error_is_reported() {
        let src = FakeSource::closed_gops(2, 24, 0);
        let mut nav = patched(
            &src,
            Patched {
                fail_read: Some(3),
                ..Patched::default()
            },
        );
        assert_eq!(
            nav.frame(10, small(), None, &never),
            Err(FrameError::Io(AuReadError::Modified))
        );
        get(&mut nav, 30);
    }

    #[test]
    fn missing_target_is_retried_once_then_reported() {
        // L'index annonce un IDR en 5 ; pour le décodeur c'est une P sans référence, jamais émise.
        let src = FakeSource::closed_gops(1, 8, 0);
        let mut nav = patched(
            &src,
            Patched {
                fake_idr: Some(5),
                ..Patched::default()
            },
        );
        nav.probe_size(&never).unwrap();
        let sent = nav.stats().aus_sent;
        let err = nav.frame(5, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        // Un seul essai : il partait déjà du RAP (supposé) 5, avec un décodeur remis à zéro.
        assert_eq!(nav.stats().aus_sent - sent, 3);
        get(&mut nav, 4);
    }

    // ------------------------------------------------ ordre de décodage (ES bruts, C21)

    /// Source en ordre de décodage tirée de `src` (comme un ES brut) : `pres_idx = decode_idx`,
    /// `pts = decode_idx × PTS_STEP` ; et l'ordre de sortie du décodeur, celui de la présentation
    /// de `src` (POC d'un vrai décodeur).
    fn in_decode_order(src: &FakeSource) -> (FakeSource, Vec<i64>) {
        let keys = (0..src.len())
            .map(|d| i64::from(src.entry(d).unwrap().pres_idx))
            .collect();
        let entries = (0..src.len())
            .map(|d| FrameEntry {
                pres_idx: d,
                pts: i64::from(d) * crate::fake::PTS_STEP,
                ..src.entry(d).unwrap()
            })
            .collect();
        let out = FakeSource::from_entries(src.codec(), entries).with_pts_order(PtsOrder::Decode);
        (out, keys)
    }

    fn decode_nav(src: &FakeSource, keys: &[i64], latency: u32) -> Navigator {
        nav_with(FakeFactory {
            latency,
            output_key: Some(keys.to_vec()),
            ..FakeFactory::new(src)
        })
    }

    fn poc_keys(gops: u32, gop_len: u32, bframes: u32) -> Vec<i64> {
        in_decode_order(&FakeSource::closed_gops(gops, gop_len, bframes)).1
    }

    #[test]
    fn decode_order_source_serves_every_frame() {
        let src = FakeSource::decode_order(3, 12, 2);
        assert_eq!(src.pts_order(), PtsOrder::Decode);
        let keys = poc_keys(3, 12, 2);
        for latency in [0, 1, 4] {
            // Sauts au hasard (avec préemptions), puis pas en avant et en arrière.
            let mut nav = decode_nav(&src, &keys, latency);
            let mut rng = Lcg(0xDEC0);
            for _ in 0..60 {
                let d = rng.below(src.len());
                assert!(!get_maybe_preempted(&mut nav, &mut rng, d).corrupt);
            }
            for d in 0..src.len() {
                get(&mut nav, d);
            }
            for d in (0..src.len()).rev() {
                get(&mut nav, d);
            }
            assert_eq!(nav.take_events(), []);
            // Chaque image demandée seule, sur un navigateur neuf (sans cache).
            for d in 0..src.len() {
                let mut nav = decode_nav(&src, &keys, latency);
                match nav.frame(d, small(), None, &never) {
                    Ok(f) => assert_eq!(oracle(&f.image), Some(d), "image {d}"),
                    Err(e) => panic!("image {d} (latence {latency}) : {e:?}"),
                }
            }
        }
    }

    #[test]
    fn decode_order_open_gops_serve_every_decodable_frame() {
        for base in [
            FakeSource::open_gops(4, 24, 2),
            FakeSource::open_gops(4, 24, 3).with_radl(),
            hierarchical(4),
        ] {
            let (src, keys) = in_decode_order(&base);
            let mut nav = decode_nav(&src, &keys, 1);
            let mut rng = Lcg(0x0DEC);
            let decodable: Vec<u32> = (0..src.len())
                .filter(|&d| start_for(&src, d).is_ok())
                .collect();
            for _ in 0..80 {
                let d = decodable[rng.below(u32::try_from(decodable.len()).unwrap()) as usize];
                get_maybe_preempted(&mut nav, &mut rng, d);
            }
            for &d in &decodable {
                get(&mut nav, d);
            }
            assert_eq!(nav.take_events(), []);
        }
    }

    #[test]
    fn decode_order_sequential_step_continues_decoding() {
        // `reusable` en ordre de décodage : la sortie de l'image demandée ne borne pas la session.
        let src = FakeSource::decode_order(10, 24, 2);
        let keys = poc_keys(10, 24, 2);
        let mut nav = decode_nav(&src, &keys, 1);
        get(&mut nav, 30);
        let before = nav.stats().aus_sent;
        for d in 31..=60 {
            get(&mut nav, d);
        }
        let sent = nav.stats().aus_sent - before;
        assert!(
            sent <= 30 + 4,
            "{sent} AU envoyées pour 30 images suivantes"
        );
        // Pas en arrière servi par le cache (fenêtre arrière), sans nouvel envoi.
        let sent = nav.stats().aus_sent;
        get(&mut nav, 59);
        get(&mut nav, 58);
        assert_eq!(nav.stats().aus_sent, sent);
    }

    #[test]
    fn decode_order_duplicate_pts_never_serves_a_wrong_frame() {
        // Index qui viole le contrat (PTS répété) : l'image sortie sous ce PTS n'est jamais
        // attribuée, dans un sens comme dans l'autre.
        let (base, keys) = in_decode_order(&FakeSource::closed_gops(1, 8, 2));
        let dup = base.entry(1).unwrap().pts;
        let entries: Vec<FrameEntry> = (0..base.len())
            .map(|d| {
                let mut e = base.entry(d).unwrap();
                if d == 3 {
                    e.pts = dup;
                }
                e
            })
            .collect();
        let src = FakeSource::from_entries(base.codec(), entries).with_pts_order(PtsOrder::Decode);
        let mut refused = 0;
        for (d, dir) in [
            (1, Direction::Backward),
            (1, Direction::Forward),
            (3, Direction::Backward),
            (3, Direction::Forward),
        ] {
            let mut nav = decode_nav(&src, &keys, 4);
            match nav.prefetch_frame(d, small(), dir, &never) {
                Ok(frame) => assert_eq!(oracle(&frame.image), Some(d), "image {d} ({dir:?})"),
                Err(e) => {
                    // m4 : la clé interne n'est jamais présentée comme un PTS.
                    assert_eq!(
                        e,
                        FrameError::DuplicateKey { pres_idx: d },
                        "image {d} ({dir:?})"
                    );
                    assert!(!e.to_string().contains("PTS"), "{e}");
                    assert!(!e.to_string().contains(&dup.to_string()), "{e}");
                    refused += 1;
                }
            }
            for p in [0, 2, 4, 5] {
                let frame = nav.frame(p, small(), None, &never).unwrap();
                assert_eq!(oracle(&frame.image), Some(p), "image {p}");
            }
        }
        assert!(
            refused > 0,
            "aucune demande refusée : le cas du doublon n'est pas exercé"
        );
    }

    #[test]
    fn decode_order_last_frame_is_served_after_drain() {
        let (src, keys) = in_decode_order(&FakeSource::closed_gops(2, 24, 2));
        let last = src.len() - 1;
        let mut nav = decode_nav(&src, &keys, 1);
        get(&mut nav, last);
        let mut nav = decode_nav(&src, &keys, 1);
        for d in last - 6..=last {
            get(&mut nav, d);
        }
        for d in (last - 6..last).rev() {
            get(&mut nav, d);
        }
    }

    #[test]
    fn decode_order_missing_target_is_reported() {
        // L'index annonce un IDR en 5 ; pour le décodeur c'est une P sans référence, jamais
        // émise : erreur, jamais une autre image, puis la navigation continue.
        let (src, _) = in_decode_order(&FakeSource::closed_gops(1, 8, 0));
        let mut nav = patched(
            &src,
            Patched {
                fake_idr: Some(5),
                ..Patched::default()
            },
        );
        let err = nav.frame(5, small(), None, &never).unwrap_err();
        assert!(
            matches!(&err, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData),
            "{err:?}"
        );
        get(&mut nav, 4);
    }

    #[test]
    fn decode_order_session_memory_is_bounded() {
        // AU envoyées dont l'image ne sort jamais : l'attente est bornée, et une image oubliée
        // n'est plus attribuable (jamais servie à tort).
        let mut s = Session::new(0, PtsOrder::Decode);
        for d in 0..10_000 {
            s.sent(d * 3600);
        }
        assert!(
            s.in_flight.len() <= DECODE_IN_FLIGHT,
            "{}",
            s.in_flight.len()
        );
        assert!(!s.attributable(0));
        assert!(s.attributable(9_999 * 3600));
        // Sortie hors d'ordre : seul le PTS sorti quitte l'attente.
        s.output(9_998 * 3600);
        assert!(s.attributable(9_999 * 3600));
        assert!(s.attributable(9_997 * 3600));
        assert!(!s.attributable(9_998 * 3600));
        // PTS qui ne croît pas (contrat violé) : ambigu.
        s.sent(9_999 * 3600);
        assert!(!s.attributable(9_999 * 3600));
        s.sent(5);
        assert!(!s.attributable(5));
    }

    #[test]
    fn presentation_session_rules_are_unchanged() {
        let mut s = Session::new(0, PtsOrder::Presentation);
        for pts in [0, 7200, 3600] {
            s.sent(pts);
        }
        assert!(s.attributable(3600));
        s.output(3600);
        // R20 : rien sous la dernière sortie, même en attente.
        assert!(!s.attributable(0));
        assert!(s.attributable(7200));
        s.sent(3600);
        assert!(!s.attributable(3600));
    }
}
