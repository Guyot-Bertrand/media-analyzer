//! Contrôle des manifestes (spec §3.3, §3.3 bis) : analyse de fond d'un manifeste ouvert,
//! rattachée au manifeste (pas à une variante), une fois par ouverture.
//!
//! - **Phase 1, reconstitution** (`HLS.RECON.04`) : playlists en direct (réglage
//!   `ott.reconstruct`, [`ControlOptions::reconstruct_live`]), ou la variante demandée
//!   ([`ControlOptions::only`]) ; [`ControlEvent::Reconstructed`] précède tout sondage de la
//!   variante. Le budget du manifeste (`MAX_MANIFEST_SEGMENTS`) compte les segments déjà
//!   reconstitués.
//! - **Contrôles entre variantes** (sous-famille `Manifest`) : durée totale et nombre de
//!   segments des variantes vidéo, comparés à la **variante de base** (1re variante vidéo
//!   analysable dans l'ordre du maître).
//! - **Phase 2, sondages** (sous-famille `Segments`) : chaque segment de chaque playlist média
//!   distincte (variantes, puis rendus), reconstitués compris (`reconstructed`), est sondé
//!   ([`Resolver::probe_size`] : `HEAD`, ou `GET` du premier octet si `HEAD` est refusé) ; pour
//!   une variante vidéo lisible (claire ou `SAMPLE-AES`), sa tête est lue
//!   ([`super::probe_head`] : 64 Kio, puis par doublement jusqu'à [`HEAD_PROBE_BYTES`]) pour
//!   l'alignement des segments ([`ControlEvent::Alignment`], `hls-segment-misaligned`), le point
//!   d'accès en tête, `CODECS` et `RESOLUTION` (tête du 1er segment qui les montre). Le débit
//!   crête et moyen (taille × 8 / `EXTINF` ; durée moyenne des listés pour un reconstitué) est
//!   comparé à `BANDWIDTH` et `AVERAGE-BANDWIDTH` à la fin de la variante et de son rendu audio
//!   séparé, dont le débit moyen s'ajoute (flux de variante entier).
//! - **Alignement des segments** : écart entre le 1er PTS du segment k d'une variante vidéo et
//!   celui de la variante de base, tolérance [`ControlOptions::align_tolerance_ms`] en vigueur
//!   au contrôle (0 : demi-durée d'image mesurée, 20 ms à défaut), notée dans le message. Rien à
//!   voir avec l'écart de multiplexage des pistes d'un programme (`MUX_SKEW_LIMIT_S`).
//! - **Résultats au fil de l'eau** : chaque message, alignement et progression est rendu au
//!   `sink` dès qu'il est connu ; la progression croît de 0 à 1 (1 seulement à la fin).
//! - **Bornes** : [`NET_CONNECTIONS`] requêtes en vol au plus (autant de fils de sondage, chacun
//!   une requête à la fois) ; au plus `2 × NET_CONNECTIONS` sondages en file ; tête lue au plus
//!   [`HEAD_PROBE_BYTES`] par segment ; une playlist partagée par plusieurs variantes n'est
//!   sondée qu'une fois (le budget de lecture du manifeste borne donc le nombre de sondages),
//!   ses mesures servent aux contrôles déclaratifs de chacune (linéaires en variantes) ; ses
//!   alignements sont rendus une fois, sous sa 1re variante ([`AlignmentTable::column`] y
//!   ramène les autres). Variantes et rendus : au plus `ma_hls::MAX_VARIANTS_PER_PLAYLIST`
//!   chacun (au-delà, écartés à la lecture, `hls-too-many-entries`). Sans fil de sondage, le
//!   contrôle s'arrête sans conclure (pas de progression 1).
//!   Mémoire : le 1er PTS de chaque segment de la variante de base, et les écarts en attente de
//!   la base.
//! - **Annulation** (`NET.CANCEL.01`) : `cancel` est observé par tranches de 50 ms ; [`ManifestControl::run`]
//!   rend la main sans attendre les sondages en cours. Les fils détachés s'arrêtent après leur
//!   requête en cours (délais du client, ou 50 ms après la levée du jeton du résolveur).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use ma_core::{Codec, Family, Message, MessageSink, MsgDef, Param, Severity, TrackKind};
use ma_hls::{ByteRange, MediaPlaylist, RenditionKind};
use ma_io::{IoError, NetErrorKind};
use ma_store::{ReadLane, RunKind, RunStatus, Store, StoreError};
use url::Url;

use super::events::{EVENTS_SUB_FAMILY, declared_tags, playlist_name};
use super::head_probe::{
    HEAD_PROBE_BYTES, HEAD_PROBE_FIRST, HeadProbe, InitInfo, init_info, probe_head,
    probe_head_final, probe_head_fmp4, probe_head_fmp4_final, ts_diff,
};
use super::hls::{SEGMENTS_SUB_FAMILY, error_code, inits_of, is_video, net_kind, playlist_of};
use super::reconstruct::{Reconstructed, reconstruct_variant};
use super::table::SegmentState;
use super::{NET_CONNECTIONS, OttManifest, OttMedia, VariantRef, shown_url};
use crate::messages::{
    HLS_AVERAGE_BANDWIDTH_OFF, HLS_AVERAGE_BANDWIDTH_UNCHECKED, HLS_BANDWIDTH_EXCEEDED,
    HLS_CODECS_MISMATCH, HLS_CUE_WITHOUT_SCTE35, HLS_DURATION_MISMATCH, HLS_RESOLUTION_MISMATCH,
    HLS_SCTE35_NOT_DECLARED, HLS_SEGMENT_COUNT_MISMATCH, HLS_SEGMENT_MISALIGNED,
    HLS_SEGMENT_NOT_RAP, HLS_SEGMENT_UNREACHABLE,
};
use crate::registry::{Location, Resolver};

/// Sous-famille (famille `Hls`) des contrôles entre variantes.
pub const MANIFEST_SUB_FAMILY: &str = "Manifest";
/// Tolérance de l'alignement des segments quand la durée d'image est inconnue (ms).
pub const DEFAULT_ALIGN_TOLERANCE_MS: f64 = 20.0;
/// Écart admis entre le débit mesuré et `BANDWIDTH` (crête) ou `AVERAGE-BANDWIDTH` (moyen).
pub const BANDWIDTH_MARGIN: f64 = 0.10;

/// Tranche d'attente des résultats (observation du jeton).
pub(super) const SLICE: Duration = Duration::from_millis(50);
/// Sondages en file au plus.
pub(super) const QUEUED: usize = 2 * NET_CONNECTIONS;
/// Échec d'un sondage qui a paniqué.
pub(super) const PROBE_PANIC: &str = "ott-probe-panic";
/// Ticks à 90 kHz par milliseconde.
const TICKS_PER_MS: f64 = 90.0;

/// Horodatage ou écart à 90 kHz (33 bits au plus : exact en `f64`) en millisecondes.
#[expect(
    clippy::cast_precision_loss,
    reason = "valeur de 34 bits au plus, exacte"
)]
pub(super) fn ticks_ms(t: i64) -> f64 {
    t as f64 / TICKS_PER_MS
}

/// Taille ou débit en `f64` (au-delà de 2^53, l'ordre de grandeur suffit).
#[expect(
    clippy::cast_precision_loss,
    reason = "taille ou débit, ordre de grandeur"
)]
fn real(n: u64) -> f64 {
    n as f64
}

/// Débit mesuré (positif) arrondi à l'entier inférieur.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "débit positif et fini, borné par u64 (saturation)"
)]
fn bps(x: f64) -> u64 {
    x.max(0.0) as u64
}

/// Ce que le contrôle produit au fil de l'eau (résultats partiels consultables, spec §3.3).
#[derive(Debug, Clone)]
pub enum ControlEvent {
    /// Phase 1 : segments reconstitués de la variante, rendus avant tout sondage de celle-ci.
    Reconstructed {
        variant: u32,
        result: Arc<Reconstructed>,
    },
    Message(Message),
    /// 1er PTS (et durée d'image) mesuré en tête du segment de séquence `seq` d'une playlist
    /// vidéo, rendu sous sa 1re variante (une fois pour toutes celles qui la partagent) ; tenu
    /// par [`AlignmentTable`]. DASH : `seq` = Period (32 bits de poids fort) et rang du segment ;
    /// `first_pts` compté depuis le début de la Period (`presentationTimeOffset` retiré) ; colonnes
    /// de [`AlignmentTable::grouped`].
    Alignment {
        seq: u64,
        variant: u32,
        first_pts: Option<i64>,
        frame_duration: Option<i64>,
    },
    /// DASH : variantes comparées entre elles (vidéo d'un même `AdaptationSet` d'une Period), dans
    /// l'ordre du MPD ; rendu une fois, avant tout [`ControlEvent::Alignment`], pour former la table
    /// par [`AlignmentTable::grouped`].
    AlignmentGroups(Vec<Vec<u32>>),
    /// DASH : base des écarts mesurés du groupe de `variant` : la 1re dont une tête est lisible
    /// ([`AlignmentTable::set_base`]). Rendu une fois par groupe qui en a une, avant ses messages
    /// d'écart mesuré.
    AlignmentBase {
        variant: u32,
        /// Segments absents de la base, placés par leurs voisins (`seq`, début) : ils jugent les
        /// autres variantes, sans être des mesures ([`AlignmentTable::place_base`]).
        placed: Vec<(u64, i64)>,
    },
    /// Croissante, de 0 à 1 (1 : contrôle fini).
    Progress(f32),
    /// DASH : index `sidx` de la Representation `SegmentBase` `rep`, lu par le contrôle (ou repris
    /// de la session) ([`super::DashControl`]). Un fichier n'est sondé qu'après son premier
    /// index, rendu ou illisible ; ses autres index peuvent être rendus après ce sondage.
    Indexed {
        rep: ma_dash::RepRef,
        index: Arc<super::SidxIndex>,
    },
    /// Fin de la phase 1 (reconstitutions) : toute variante qui devait l'être l'est (ou ne
    /// peut pas l'être) ; rendu une fois, avant tout sondage.
    ReconstructionDone,
}

/// Réglages d'un contrôle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlOptions {
    /// Reconstituer les playlists en direct (réglage `ott.reconstruct`).
    pub reconstruct_live: bool,
    /// Une seule variante (reconstitution à la demande, même VOD) : ni rendus ni contrôles entre
    /// variantes.
    pub only: Option<u32>,
    /// DASH : variante à analyser d'abord. Les index et les segments de sa suite de Period sont
    /// demandés avant les autres (l'ordre des lectures seulement : rien n'est écarté).
    pub first: Option<u32>,
    /// Tolérance de l'alignement des segments (`ott.align_tolerance_ms`) ; 0 : demi-durée
    /// d'image mesurée, [`DEFAULT_ALIGN_TOLERANCE_MS`] si elle est inconnue.
    pub align_tolerance_ms: f64,
}

impl Default for ControlOptions {
    fn default() -> ControlOptions {
        ControlOptions {
            reconstruct_live: true,
            only: None,
            first: None,
            align_tolerance_ms: 0.0,
        }
    }
}

/// Contrôle des manifestes (voir le module).
#[derive(Debug, Clone, Copy)]
pub struct ManifestControl;

/// Playlist média contrôlée : variante ou rendu.
#[allow(clippy::struct_excessive_bools)] // états indépendants d'une cible
struct Target {
    which: VariantRef,
    playlist: Arc<MediaPlaylist>,
    recon: Option<Arc<Reconstructed>>,
    /// Variante vidéo (alignement, contrôles entre variantes).
    video: bool,
    /// Tête lisible (vidéo claire ou `SAMPLE-AES`).
    heads: bool,
    independent: bool,
    /// Durée prise pour un segment reconstitué : moyenne des `EXTINF` listés.
    mean_duration: f64,
    remaining: usize,
    peak: Option<(f64, u64)>,
    bits: f64,
    secs: f64,
    /// Tête du 1er segment (le plus petit rang) qui montre le SPS, et celle qui montre le codec.
    head_full: Option<(usize, HeadProbe)>,
    head_codec: Option<(usize, Codec)>,
    /// Autres variantes de la même playlist média (sondée une fois) : contrôles propres à
    /// chaque variante, alignement rendu sous chaque numéro.
    also: Vec<u32>,
    /// fMP4 (`EXT-X-MAP`) : init de chaque segment (indice dans `inits`, `None` : aucun) ; init
    /// lu une fois par cible et par section d'initialisation, au 1er sondage qui en a besoin.
    seg_inits: Vec<Option<u32>>,
    inits: Vec<Arc<InitSlot>>,
    /// Sondages finis.
    finished: bool,
}

/// Rendu audio séparé d'une variante (débit du flux de variante entier).
#[derive(Debug, Clone, Copy)]
enum Audio {
    /// Pas de groupe `AUDIO`, ou audio porté par la playlist de la variante.
    Muxed,
    /// Rendu `rendition` dont le débit n'est pas mesuré (playlist injoignable, ou non sondée).
    Unknown(u32),
    /// Rendu `rendition`, sondé par la cible `t`.
    Probed(u32, usize),
}

/// Message situé dans la playlist `which` (variante : son numéro aussi).
fn place(m: Message, which: VariantRef) -> Message {
    match which {
        VariantRef::Variant(n) => m
            .param("variant", Param::UInt(u64::from(n)))
            .param("playlist", Param::Text(format!("variant:{n}"))),
        VariantRef::Rendition(n) => m.param("playlist", Param::Text(format!("rendition:{n}"))),
    }
}

/// Message de la variante `id`.
fn variant_message(
    id: u32,
    def: &'static MsgDef,
    severity: Severity,
    sub: &'static str,
) -> Message {
    place(
        Message::new(def, severity, Family::Hls, sub),
        VariantRef::Variant(id),
    )
}

/// Segment d'une cible, au rang `i` du plan `avant + listés + après`.
struct Seg {
    seq: u64,
    url: Option<Url>,
    reconstructed: bool,
    duration: Option<f64>,
    byterange: Option<ByteRange>,
}

impl Target {
    fn len(&self) -> usize {
        self.playlist.segments.len() + self.recon.as_ref().map_or(0, |r| r.len())
    }

    fn seg(&self, i: usize) -> Option<Seg> {
        let before = self.recon.as_ref().map_or(0, |r| r.before.len());
        let listed = self.playlist.segments.len();
        let plan = |p: &super::SegmentPlan| Seg {
            seq: p.seq,
            url: Some(p.uri.clone()),
            reconstructed: true,
            duration: None,
            byterange: None,
        };
        if i < before {
            return self.recon.as_ref().and_then(|r| r.before.get(i)).map(plan);
        }
        if let Some(s) = self.playlist.segments.get(i - before) {
            return Some(Seg {
                seq: s.seq,
                url: super::cited(&s.uri).ok(),
                reconstructed: false,
                duration: Some(s.duration),
                byterange: s.byterange,
            });
        }
        self.recon
            .as_ref()
            .and_then(|r| r.after.get(i - before - listed))
            .map(plan)
    }

    /// Init du segment au rang `i` du plan (fMP4) ; un segment reconstitué prend celui du 1er
    /// (avant) ou du dernier (après) segment listé.
    fn init_of(&self, i: usize) -> Option<Arc<InitSlot>> {
        if self.inits.is_empty() {
            return None;
        }
        let before = self.recon.as_ref().map_or(0, |r| r.before.len());
        let k = if i < before {
            self.seg_inits.first()
        } else {
            self.seg_inits
                .get(i - before)
                .or_else(|| self.seg_inits.last())
        };
        k.copied()
            .flatten()
            .and_then(|k| self.inits.get(k as usize))
            .cloned()
    }

    fn message(&self, def: &'static MsgDef, severity: Severity, sub: &'static str) -> Message {
        place(Message::new(def, severity, Family::Hls, sub), self.which)
    }

    fn seg_message(
        &self,
        def: &'static MsgDef,
        severity: Severity,
        sub: &'static str,
        i: usize,
        seg: &Seg,
    ) -> Message {
        let mut m = self
            .message(def, severity, sub)
            .param("segment", Param::UInt(i as u64))
            .param("number", Param::UInt(seg.seq));
        if let Some(u) = &seg.url {
            m = m.param("uri", Param::Text(shown_url(u)));
        }
        if seg.reconstructed {
            m = m.reconstructed();
        }
        m
    }

    fn variant_id(&self) -> Option<u32> {
        match self.which {
            VariantRef::Variant(n) => Some(n),
            VariantRef::Rendition(_) => None,
        }
    }

    /// Variantes de la playlist : la sienne, puis celles qui la partagent.
    fn variant_ids(&self) -> Vec<u32> {
        self.variant_id()
            .into_iter()
            .chain(self.also.iter().copied())
            .collect()
    }
}

/// Init d'une variante fMP4, lu une fois (les sondages qui l'attendent en même temps le
/// partagent) ; `None` : illisible, injoignable ou sans vidéo (têtes non mesurées).
pub(super) struct InitSlot {
    url: Url,
    byterange: Option<ByteRange>,
    info: OnceLock<Option<InitInfo>>,
}

impl InitSlot {
    /// Ce que l'init donne (lu au 1er appel, au plus [`HEAD_PROBE_BYTES`] octets).
    fn get(&self, resolver: &dyn Resolver) -> Option<&InitInfo> {
        self.info
            .get_or_init(|| {
                let loc = Location::Url(self.url.clone());
                let range = if let Some(r) = self.byterange {
                    r.offset..r.offset.saturating_add(r.len.min(HEAD_PROBE_BYTES))
                } else {
                    let size = resolver.probe_size(&loc).ok()?;
                    0..size.map_or(HEAD_PROBE_BYTES, |s| s.min(HEAD_PROBE_BYTES))
                };
                let bytes = resolver.read_head(&loc, range.clone()).ok()?;
                let room = usize::try_from(range.end - range.start).unwrap_or(usize::MAX);
                init_info(&bytes[..bytes.len().min(room)])
            })
            .as_ref()
    }
}

/// Sondage d'un segment.
pub(super) struct Job {
    pub(super) target: usize,
    pub(super) index: usize,
    pub(super) url: Url,
    pub(super) byterange: Option<ByteRange>,
    pub(super) head: bool,
    /// Variante fMP4 : son init (tête lue par `probe_head_fmp4`).
    pub(super) init: Option<Arc<InitSlot>>,
}

/// Résultat d'un sondage : taille (si connue) et tête, ou l'échec.
pub(super) type Outcome = Result<(Option<u64>, Option<HeadProbe>), IoError>;

/// Sonde un segment (voir le module) ; `stop` interrompt l'élargissement de la tête.
pub(super) fn probe_job(resolver: &dyn Resolver, job: &Job, stop: &AtomicBool) -> Outcome {
    let loc = Location::Url(job.url.clone());
    let (base, size) = match job.byterange {
        Some(r) => (r.offset, Some(r.len)),
        None => (0, resolver.probe_size(&loc)?),
    };
    if !job.head {
        if job.byterange.is_some() {
            let end = base.saturating_add(size.unwrap_or(1).min(1));
            match resolver.read_head(&loc, base..end) {
                // Serveur sans `Range` et plage lointaine : présent, rien de lu.
                Ok(_)
                | Err(IoError::Net {
                    kind: NetErrorKind::TooLarge,
                    ..
                }) => {}
                Err(e) => return Err(e),
            }
        }
        return Ok((size, None));
    }
    // fMP4 : init lu (une fois) avant la tête ; illisible : tête non mesurée.
    let init = match &job.init {
        Some(slot) => match slot.get(resolver) {
            Some(i) => Some(i),
            None => return Ok((size, None)),
        },
        None => None,
    };
    let fin = |buf: &[u8]| match init {
        Some(i) => probe_head_fmp4_final(buf, i),
        None => probe_head_final(buf),
    };
    let mut buf: Vec<u8> = Vec::new();
    let mut want = HEAD_PROBE_FIRST;
    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok((size, None));
        }
        let limit = size.map_or(want, |s| want.min(s));
        let from = buf.len() as u64;
        let chunk = if from < limit {
            match resolver.read_head(&loc, base.saturating_add(from)..base.saturating_add(limit)) {
                Ok(c) => c,
                // Plage sans `HEAD` : la lecture tient lieu de sonde de présence, sauf refus
                // `TooLarge` (serveur sans `Range`, plage lointaine) : présent, tête inconnue.
                Err(e)
                    if buf.is_empty()
                        && job.byterange.is_some()
                        && !matches!(
                            e,
                            IoError::Net {
                                kind: NetErrorKind::TooLarge,
                                ..
                            }
                        ) =>
                {
                    return Err(e);
                }
                Err(
                    e @ IoError::Net {
                        kind: NetErrorKind::Cancelled,
                        ..
                    },
                ) => return Err(e),
                // Joignable (`HEAD`) mais tête illisible : rien de mesuré.
                Err(_) => return Ok((size, (!buf.is_empty()).then(|| fin(&buf)))),
            }
        } else {
            Vec::new()
        };
        // Jamais plus que demandé (résolveur hostile) : la tête reste bornée.
        let room = usize::try_from(limit.saturating_sub(from)).unwrap_or(usize::MAX);
        let short = chunk.len() < room;
        buf.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if short || limit < want || want >= HEAD_PROBE_BYTES {
            return Ok((size, Some(fin(&buf))));
        }
        let probed = match init {
            Some(i) => probe_head_fmp4(&buf, i),
            None => probe_head(&buf),
        };
        match probed {
            Ok(h) => return Ok((size, Some(h))),
            Err(_) => want = (want * 2).min(HEAD_PROBE_BYTES),
        }
    }
}

/// Fils de travail détachés ([`NET_CONNECTIONS`]), arrêtés au `Drop` : chaque tâche `J` est
/// rendue avec son résultat `R`, `None` si le travail a paniqué.
pub(super) struct Pool<J, R> {
    pub(super) jobs: Option<mpsc::Sender<J>>,
    pub(super) results: mpsc::Receiver<(J, Option<R>)>,
    stop: Arc<AtomicBool>,
}

impl<J: Send + 'static, R: Send + 'static> Pool<J, R> {
    /// `threads` fils nommés `name` ([`NET_CONNECTIONS`] ; autre nombre : tests) qui font `work`,
    /// dont le jeton est levé au `Drop`.
    pub(super) fn new(
        threads: usize,
        name: &str,
        work: impl Fn(&J, &AtomicBool) -> R + Send + Sync + 'static,
    ) -> Pool<J, R> {
        let (job_tx, job_rx) = mpsc::channel::<J>();
        let (res_tx, res_rx) = mpsc::channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let stop = Arc::new(AtomicBool::new(false));
        let work = Arc::new(work);
        for _ in 0..threads {
            let job_rx = Arc::clone(&job_rx);
            let res_tx = res_tx.clone();
            let work = Arc::clone(&work);
            let stop = Arc::clone(&stop);
            // Fil refusé par le système : les autres prennent la file (aucun : l'envoi échoue,
            // le contrôle s'arrête sans conclure).
            drop(
                std::thread::Builder::new()
                    .name(name.to_owned())
                    .spawn(move || {
                        loop {
                            let job = job_rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
                            let Ok(job) = job else { break };
                            if stop.load(Ordering::SeqCst) {
                                break;
                            }
                            // Un résolveur qui panique rend un échec : la boucle n'attend jamais
                            // un résultat qui ne viendra pas.
                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                work(&job, &stop)
                            }))
                            .ok();
                            if res_tx.send((job, r)).is_err() {
                                break;
                            }
                        }
                    }),
            );
        }
        Pool {
            jobs: Some(job_tx),
            results: res_rx,
            stop,
        }
    }
}

impl<J, R> Drop for Pool<J, R> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.jobs = None;
    }
}

/// 1er PTS mesuré d'un segment d'une variante qui attend celui de la base.
struct Pending {
    target: usize,
    index: usize,
    pts: i64,
    frame: Option<i64>,
}

/// État d'un contrôle.
struct Control<'m, 's> {
    manifest: &'m OttManifest,
    opts: ControlOptions,
    targets: Vec<Target>,
    /// Cible de la variante de base.
    base: Option<usize>,
    /// 1er PTS (et durée d'image) de chaque segment de la base, par séquence.
    base_pts: HashMap<u64, (i64, Option<i64>)>,
    pending: HashMap<u64, Vec<Pending>>,
    sink: &'s mut dyn FnMut(ControlEvent),
    progress: f32,
    /// Fils de sondage.
    threads: usize,
    /// Variantes dont les débits sont contrôlés.
    bw_done: HashSet<u32>,
    /// Cible de chaque variante (par numéro), résolue avant les sondages.
    variant_target: Vec<Option<usize>>,
    /// Rendu audio séparé de chaque variante (par numéro).
    audio_of: Vec<Audio>,
    /// Par cible : variantes dont elle porte le rendu audio séparé.
    dependents: Vec<Vec<u32>>,
    cancel: &'m AtomicBool,
}

impl Control<'_, '_> {
    fn emit(&mut self, m: Message) {
        (self.sink)(ControlEvent::Message(m));
    }

    /// Progression `p`, rendue seulement si elle avance d'au moins 0,1 % (ou atteint 1).
    fn advance(&mut self, p: f32) {
        let p = p.clamp(0.0, 1.0);
        if (p >= 1.0 && self.progress < 1.0) || p >= self.progress + 0.001 {
            self.progress = p;
            (self.sink)(ControlEvent::Progress(p));
        }
    }

    /// Durée totale et nombre de segments des variantes vidéo contre la base (`HLS.CHECK.04`,
    /// `HLS.CHECK.05`).
    fn compare_variants(&mut self) {
        let Some(b) = self.base else { return };
        let (Some(base_id), base_pl) = (
            self.targets[b].variant_id(),
            Arc::clone(&self.targets[b].playlist),
        ) else {
            return;
        };
        let base_v = &self.manifest.variants[base_id as usize];
        let mut out = Vec::new();
        for (t, target) in self.targets.iter().enumerate() {
            if t == b || !target.video {
                continue;
            }
            let td = |p: &MediaPlaylist| {
                p.target_duration.map_or_else(
                    || {
                        p.segments
                            .iter()
                            .map(|s| s.duration)
                            .fold(0.0, f64::max)
                            .ceil()
                    },
                    f64::from,
                )
            };
            let target_d = td(&base_pl).max(td(&target.playlist));
            for id in target.variant_ids() {
                if self.cancel.load(Ordering::Relaxed) {
                    return;
                }
                let v = &self.manifest.variants[id as usize];
                if (v.listed_duration - base_v.listed_duration).abs() > target_d {
                    out.push(
                        variant_message(
                            id,
                            &HLS_DURATION_MISMATCH,
                            Severity::Warning,
                            MANIFEST_SUB_FAMILY,
                        )
                        .param("duration", Param::Text(format!("{:.3}", v.listed_duration)))
                        .param("base", Param::UInt(u64::from(base_id)))
                        .param(
                            "base_duration",
                            Param::Text(format!("{:.3}", base_v.listed_duration)),
                        )
                        .param("target", Param::Text(format!("{target_d}"))),
                    );
                } else if v.listed != base_v.listed {
                    out.push(
                        variant_message(
                            id,
                            &HLS_SEGMENT_COUNT_MISMATCH,
                            Severity::Warning,
                            MANIFEST_SUB_FAMILY,
                        )
                        .param("count", Param::UInt(u64::from(v.listed)))
                        .param("base", Param::UInt(u64::from(base_id)))
                        .param("base_count", Param::UInt(u64::from(base_v.listed))),
                    );
                }
            }
        }
        for m in out {
            self.emit(m);
        }
    }

    /// Tolérance (ms) d'un écart dont les durées d'image mesurées sont `frames`.
    fn tolerance(&self, frames: [Option<i64>; 2]) -> f64 {
        if self.opts.align_tolerance_ms > 0.0 {
            return self.opts.align_tolerance_ms;
        }
        frames
            .into_iter()
            .flatten()
            .next()
            .map_or(DEFAULT_ALIGN_TOLERANCE_MS, |d| ticks_ms(d) / 2.0)
    }

    /// Alignement d'un segment d'une variante sur celui de la base (`HLS.CHECK.07`).
    fn compare_start(&mut self, p: &Pending, base: (i64, Option<i64>)) {
        let target = &self.targets[p.target];
        let Some(seg) = target.seg(p.index) else {
            return;
        };
        let offset_ms = ticks_ms(ts_diff(p.pts, base.0));
        let tol = self.tolerance([p.frame, base.1]);
        if offset_ms.abs() <= tol {
            return;
        }
        let independent = target.independent;
        let base_id = self
            .base
            .and_then(|b| self.targets[b].variant_id())
            .unwrap_or(0);
        let m = target
            .seg_message(
                &HLS_SEGMENT_MISALIGNED,
                if independent {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                MANIFEST_SUB_FAMILY,
                p.index,
                &seg,
            )
            .param("offset_ms", Param::Text(format!("{offset_ms:.1}")))
            .param("base", Param::UInt(u64::from(base_id)))
            .param("tolerance_ms", Param::Text(format!("{tol:.1}")));
        self.emit(m);
    }

    /// Résultat du sondage du segment `index` de la cible `t`.
    fn handle(&mut self, t: usize, index: usize, outcome: Outcome) {
        let Some(seg) = self.targets[t].seg(index) else {
            return;
        };
        self.targets[t].remaining = self.targets[t].remaining.saturating_sub(1);
        match outcome {
            Err(e) => {
                let (code, status) = error_code(&net_kind(&e));
                let m = self.targets[t]
                    .seg_message(
                        &HLS_SEGMENT_UNREACHABLE,
                        Severity::Error,
                        SEGMENTS_SUB_FAMILY,
                        index,
                        &seg,
                    )
                    .param("error", Param::Text(code.to_string()))
                    .param("status", Param::UInt(status));
                self.emit(m);
            }
            Ok((size, head)) => {
                let target = &mut self.targets[t];
                let dur = seg.duration.unwrap_or(target.mean_duration);
                if let Some(size) = size
                    && dur > 0.0
                {
                    let bits = real(size) * 8.0;
                    let bps = bits / dur;
                    if target.peak.is_none_or(|(p, _)| bps > p) {
                        target.peak = Some((bps, seg.seq));
                    }
                    target.bits += bits;
                    target.secs += dur;
                }
                if let Some(h) = head {
                    self.head(t, index, &seg, h);
                }
            }
        }
        if self.targets[t].remaining == 0 {
            self.finish(t);
        }
    }

    /// Tête mesurée d'un segment d'une variante vidéo.
    fn head(&mut self, t: usize, index: usize, seg: &Seg, h: HeadProbe) {
        let target = &mut self.targets[t];
        if (h.resolution.is_some() || h.profile_level.is_some())
            && target.head_full.as_ref().is_none_or(|(i, _)| index < *i)
        {
            target.head_full = Some((index, h));
        }
        if let Some(c) = h.codec
            && target.head_codec.is_none_or(|(i, _)| index < i)
        {
            target.head_codec = Some((index, c));
        }
        // Un alignement par playlist, sous sa 1re variante (celles qui la partagent sont des
        // alias : `AlignmentTable::column`).
        let Some(variant) = target.variant_id() else {
            return;
        };
        let not_rap = target.independent && h.first_is_rap == Some(false);
        (self.sink)(ControlEvent::Alignment {
            seq: seg.seq,
            variant,
            first_pts: h.first_pts,
            frame_duration: h.frame_duration,
        });
        if not_rap {
            let m = self.targets[t].seg_message(
                &HLS_SEGMENT_NOT_RAP,
                Severity::Error,
                SEGMENTS_SUB_FAMILY,
                index,
                seg,
            );
            self.emit(m);
        }
        let Some(pts) = h.first_pts else { return };
        let p = Pending {
            target: t,
            index,
            pts,
            frame: h.frame_duration,
        };
        if Some(t) == self.base {
            self.base_pts.insert(seg.seq, (pts, h.frame_duration));
            for q in self.pending.remove(&seg.seq).unwrap_or_default() {
                self.compare_start(&q, (pts, h.frame_duration));
            }
        } else if self.targets[t].video
            && let Some(b) = self.base
        {
            if let Some(&base) = self.base_pts.get(&seg.seq) {
                self.compare_start(&p, base);
            } else if self.targets[b].remaining > 0 {
                self.pending.entry(seg.seq).or_default().push(p);
            }
        }
    }

    /// Fin des sondages d'une cible : `CODECS`, `RESOLUTION` de chaque variante de sa playlist
    /// (`HLS.CHECK.09`, `HLS.CHECK.10`), puis les débits prêts ([`Control::check_bandwidths`]).
    fn finish(&mut self, t: usize) {
        if Some(t) == self.base {
            // Les écarts en attente n'auront plus de base.
            self.pending.clear();
        }
        self.targets[t].finished = true;
        let target = &self.targets[t];
        let mut out = Vec::new();
        for id in target.variant_ids() {
            if self.cancel.load(Ordering::Relaxed) {
                return;
            }
            let v = &self.manifest.variants[id as usize];
            if let (Some(declared), Some((_, codec))) = (&v.codecs, target.head_codec)
                && let Some((family, pl)) = declared_video(declared)
            {
                let measured = target.head_full.and_then(|(_, h)| h.profile_level);
                let differs =
                    family != codec || matches!((pl, measured), (Some(a), Some(b)) if a != b);
                if differs {
                    let (profile, level) = measured.unwrap_or((0, 0));
                    out.push(
                        variant_message(
                            id,
                            &HLS_CODECS_MISMATCH,
                            Severity::Warning,
                            SEGMENTS_SUB_FAMILY,
                        )
                        .param("declared", Param::Text(declared.clone()))
                        .param("codec", Param::Text(fourcc(codec).to_string()))
                        .param("profile", Param::UInt(u64::from(profile)))
                        .param("level", Param::UInt(u64::from(level))),
                    );
                }
            }
            if let (Some(d), Some(m)) = (
                v.resolution,
                target.head_full.and_then(|(_, h)| h.resolution),
            ) && d != m
            {
                out.push(
                    variant_message(
                        id,
                        &HLS_RESOLUTION_MISMATCH,
                        Severity::Warning,
                        SEGMENTS_SUB_FAMILY,
                    )
                    .param("declared", Param::Text(format!("{}x{}", d.0, d.1)))
                    .param("measured", Param::Text(format!("{}x{}", m.0, m.1))),
                );
            }
        }
        for m in out {
            self.emit(m);
        }
        self.check_bandwidths(t);
    }

    /// Résout, avant les sondages, la cible de chaque variante et son rendu audio séparé :
    /// rendu `DEFAULT=YES` de son groupe `AUDIO`, à défaut le 1er du groupe. Linéaire en
    /// variantes et rendus.
    fn link(&mut self) {
        let m = self.manifest;
        let mut by_playlist: HashMap<usize, usize> = HashMap::new();
        self.variant_target = vec![None; m.variants.len()];
        for (t, target) in self.targets.iter().enumerate() {
            by_playlist.insert(Arc::as_ptr(&target.playlist) as usize, t);
            for id in target.variant_ids() {
                if let Some(slot) = self.variant_target.get_mut(id as usize) {
                    *slot = Some(t);
                }
            }
        }
        // Groupe → rendu choisi.
        let mut chosen: HashMap<&str, &super::OttRendition> = HashMap::new();
        for r in &m.renditions {
            if !matches!(r.kind, RenditionKind::Audio) {
                continue;
            }
            let e = chosen.entry(r.group_id.as_str()).or_insert(r);
            if r.default && !e.default {
                *e = r;
            }
        }
        self.audio_of = vec![Audio::Muxed; m.variants.len()];
        self.dependents = vec![Vec::new(); self.targets.len()];
        for (id, group) in m.variant_audio.iter().enumerate() {
            let (Some(group), Some(Some(video))) = (group, self.variant_target.get(id)) else {
                continue;
            };
            let Some(r) = chosen.get(group.as_str()).filter(|r| r.uri.is_some()) else {
                continue;
            };
            let t = m
                .rendition_playlists
                .get(r.id as usize)
                .and_then(Option::as_ref)
                .and_then(|pl| by_playlist.get(&(Arc::as_ptr(pl) as usize)).copied());
            let id = u32::try_from(id).unwrap_or(u32::MAX);
            self.audio_of[id as usize] = match t {
                Some(t) if t == *video => Audio::Muxed,
                Some(t) => {
                    self.dependents[t].push(id);
                    Audio::Probed(r.id, t)
                }
                None => Audio::Unknown(r.id),
            };
        }
    }

    /// `BANDWIDTH` et `AVERAGE-BANDWIDTH` (`HLS.CHECK.11`) des variantes qui dépendent de la
    /// cible `t` qui vient de finir (les siennes, et celles dont elle porte l'audio), si leur
    /// vidéo et leur rendu audio séparé sont sondés : ils couvrent le flux de variante entier
    /// (RFC 8216 §4.3.4.2), le débit moyen du rendu s'ajoute au débit crête et moyen de la
    /// vidéo. Débit du rendu inconnu : `AVERAGE-BANDWIDTH` non contrôlé (message
    /// d'information), la crête est contrôlée sur la vidéo seule (minorant : pas de faux
    /// avertissement).
    fn check_bandwidths(&mut self, t: usize) {
        let mut ready = Vec::new();
        let candidates = self.targets[t]
            .variant_ids()
            .into_iter()
            .chain(self.dependents[t].iter().copied())
            .collect::<Vec<u32>>();
        for id in candidates {
            if self.cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(Some(vt)) = self.variant_target.get(id as usize).copied() else {
                continue;
            };
            if !self.targets[vt].finished || self.bw_done.contains(&id) {
                continue;
            }
            let (rate, rendition) = match self.audio_of[id as usize] {
                Audio::Muxed => (Some(0.0), None),
                Audio::Unknown(r) => (None, Some(r)),
                Audio::Probed(_, a) if !self.targets[a].finished => continue,
                Audio::Probed(r, a) => {
                    let a = &self.targets[a];
                    ((a.secs > 0.0).then(|| a.bits / a.secs), Some(r))
                }
            };
            ready.push((vt, id, rate, rendition));
        }
        let mut out = Vec::new();
        for (t, id, rate, rendition) in ready {
            self.bw_done.insert(id);
            let target = &self.targets[t];
            let v = &self.manifest.variants[id as usize];
            let audio = rate.unwrap_or(0.0);
            if let (Some(bw), Some((peak, seq))) = (v.bandwidth, target.peak)
                && peak + audio > real(bw) * (1.0 + BANDWIDTH_MARGIN)
            {
                out.push(
                    variant_message(
                        id,
                        &HLS_BANDWIDTH_EXCEEDED,
                        Severity::Warning,
                        SEGMENTS_SUB_FAMILY,
                    )
                    .param("measured", Param::UInt(bps(peak + audio)))
                    .param("declared", Param::UInt(bw))
                    .param("number", Param::UInt(seq)),
                );
            }
            let Some(abw) = v.average_bandwidth.filter(|_| target.secs > 0.0) else {
                continue;
            };
            if rate.is_none() {
                out.push(
                    variant_message(
                        id,
                        &HLS_AVERAGE_BANDWIDTH_UNCHECKED,
                        Severity::Info,
                        SEGMENTS_SUB_FAMILY,
                    )
                    .param("rendition", Param::UInt(u64::from(rendition.unwrap_or(0)))),
                );
                continue;
            }
            let avg = target.bits / target.secs + audio;
            if (avg - real(abw)).abs() > real(abw) * BANDWIDTH_MARGIN {
                out.push(
                    variant_message(
                        id,
                        &HLS_AVERAGE_BANDWIDTH_OFF,
                        Severity::Warning,
                        SEGMENTS_SUB_FAMILY,
                    )
                    .param("measured", Param::UInt(bps(avg)))
                    .param("declared", Param::UInt(abw)),
                );
            }
        }
        for m in out {
            self.emit(m);
        }
    }
}

/// Code de quatre lettres d'un codec (paramètre `codec` de `hls-codecs-mismatch`).
pub(super) fn fourcc(c: Codec) -> &'static str {
    match c {
        Codec::H264 => "avc1",
        Codec::Hevc => "hvc1",
        Codec::Mpeg2 => "mp2v",
    }
}

/// Codec vidéo déclaré dans `CODECS` (1re entrée reconnue) et, s'il est lisible, son profil et
/// son niveau : `avc1.PPCCLL`, `hvc1.[A-C]P.compat.[LH]niveau…`, `mp4v.6x` (MPEG-2).
pub(super) fn declared_video(codecs: &str) -> Option<(Codec, Option<(u8, u8)>)> {
    codecs.split(',').map(str::trim).find_map(|c| {
        let (tag, rest) = c.split_once('.').unwrap_or((c, ""));
        match tag {
            "avc1" | "avc3" => {
                let hex = |r: std::ops::Range<usize>| {
                    rest.get(r).and_then(|s| u8::from_str_radix(s, 16).ok())
                };
                let pl = (rest.len() == 6)
                    .then(|| hex(0..2).zip(hex(4..6)))
                    .flatten();
                Some((Codec::H264, pl))
            }
            "hvc1" | "hev1" => {
                let mut parts = rest.split('.');
                let profile = parts
                    .next()
                    .map(|p| p.trim_start_matches(['A', 'B', 'C']))
                    .and_then(|p| p.parse::<u8>().ok());
                let level = parts
                    .nth(1)
                    .and_then(|l| l.strip_prefix(['L', 'H']))
                    .and_then(|l| l.parse::<u8>().ok());
                Some((Codec::Hevc, profile.zip(level)))
            }
            "mp4v" if rest.starts_with('6') => Some((Codec::Mpeg2, None)),
            _ => None,
        }
    })
}

impl ManifestControl {
    /// Phase 1 : reconstitution (playlists en direct si `reconstruct_live`, ou la variante
    /// `only`) ; phase 2 : sondages. Rend chaque résultat par `sink` dès qu'il est connu ;
    /// s'arrête sur `cancel` en moins de 500 ms (voir le module).
    pub fn run(
        manifest: &OttManifest,
        opts: &ControlOptions,
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(ControlEvent),
    ) {
        Self::run_threads(manifest, opts, resolver, cancel, sink, NET_CONNECTIONS);
    }

    /// [`ManifestControl::run`] avec `threads` fils de sondage.
    fn run_threads(
        manifest: &OttManifest,
        opts: &ControlOptions,
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(ControlEvent),
        threads: usize,
    ) {
        let mut c = Control {
            manifest,
            opts: *opts,
            targets: targets(manifest, opts),
            base: None,
            base_pts: HashMap::new(),
            pending: HashMap::new(),
            sink,
            progress: 0.0,
            threads,
            bw_done: HashSet::new(),
            variant_target: Vec::new(),
            audio_of: Vec::new(),
            dependents: Vec::new(),
            cancel,
        };
        c.link();
        (c.sink)(ControlEvent::Progress(0.0));
        let recon: Vec<usize> = c
            .targets
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                matches!(t.which, VariantRef::Variant(n) if opts.only == Some(n))
                    || (opts.reconstruct_live
                        && matches!(t.which, VariantRef::Variant(_))
                        && t.playlist.is_live())
            })
            .map(|(i, _)| i)
            .collect();
        let listed: usize = c.targets.iter().map(Target::len).sum();
        // Part de la phase 1 dans la progression : une reconstitution compte pour un segment.
        let share = fraction(recon.len(), recon.len() + listed);
        if !c.reconstruct(&recon, resolver, cancel, share) {
            return;
        }
        (c.sink)(ControlEvent::ReconstructionDone);
        c.base = c.targets.iter().position(|t| t.heads);
        if opts.only.is_none() {
            c.compare_variants();
        }
        if c.probe(resolver, cancel, share) && !cancel.load(Ordering::SeqCst) {
            c.advance(1.0);
        }
    }
}

/// `done / total` en fraction (0 si `total` est nul).
#[expect(
    clippy::cast_precision_loss,
    reason = "fraction d'avancement, de 0 à 1"
)]
pub(super) fn fraction(done: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        done as f32 / total as f32
    }
}

impl Control<'_, '_> {
    /// Phase 1 : reconstitution des cibles `recon` ; `false` si `cancel` est levé.
    fn reconstruct(
        &mut self,
        recon: &[usize],
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
        share: f32,
    ) -> bool {
        let mut already = 0u64;
        for (k, &t) in recon.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                return false;
            }
            let which = self.targets[t].which;
            let VariantRef::Variant(variant) = which else {
                continue;
            };
            match reconstruct_variant(self.manifest, which, resolver, cancel, already) {
                Ok((r, msgs)) => {
                    if let Some(r) = r {
                        already += r.len() as u64;
                        (self.sink)(ControlEvent::Reconstructed {
                            variant,
                            result: Arc::clone(&r),
                        });
                        self.targets[t].recon = Some(r);
                    }
                    for m in msgs {
                        self.emit(m);
                    }
                }
                Err(_) if cancel.load(Ordering::SeqCst) => return false,
                Err(_) => {}
            }
            self.advance(share * fraction(k + 1, recon.len()));
        }
        true
    }

    /// Phase 2 : sondages de tous les segments ; `false` si le contrôle est arrêté (`cancel`,
    /// jeton du résolveur levé, ou plus aucun fil de sondage).
    fn probe(&mut self, resolver: &Arc<dyn Resolver>, cancel: &AtomicBool, share: f32) -> bool {
        for t in &mut self.targets {
            t.remaining = t.len();
        }
        let lens: Vec<usize> = self.targets.iter().map(Target::len).collect();
        let total: usize = lens.iter().sum();
        let mut jobs = lens
            .iter()
            .enumerate()
            .flat_map(|(t, &n)| (0..n).map(move |i| (t, i)));
        // Cibles vides : finies tout de suite.
        for (t, &n) in lens.iter().enumerate() {
            if n == 0 {
                self.finish(t);
            }
        }
        let prober = Arc::clone(resolver);
        let pool = Pool::new(self.threads, "ma-hls-control", move |job: &Job, stop| {
            probe_job(prober.as_ref(), job, stop)
        });
        let mut outstanding = 0usize;
        let mut done = 0usize;
        loop {
            while outstanding < QUEUED {
                let Some((t, i)) = jobs.next() else { break };
                let target = &self.targets[t];
                let job = target.seg(i).and_then(|seg| {
                    Some(Job {
                        target: t,
                        index: i,
                        url: seg.url?,
                        byterange: seg.byterange,
                        head: target.heads,
                        init: target.init_of(i),
                    })
                });
                if let Some(job) = job {
                    if pool.jobs.as_ref().is_none_or(|j| j.send(job).is_err()) {
                        // Plus aucun fil (refusés par le système) : sondages perdus, contrôle
                        // arrêté sans conclure (aucun faux « injoignable », pas de fin).
                        return false;
                    }
                    outstanding += 1;
                } else {
                    // URI qui ne se résout plus : injoignable sans requête.
                    done += 1;
                    self.handle(
                        t,
                        i,
                        Err(IoError::Net {
                            kind: NetErrorKind::Protocol,
                            url: String::new(),
                        }),
                    );
                }
            }
            if outstanding == 0 {
                return true;
            }
            if cancel.load(Ordering::SeqCst) {
                return false;
            }
            match pool.results.recv_timeout(SLICE) {
                Ok((job, r)) => {
                    let (t, i) = (job.target, job.index);
                    let r = r.unwrap_or(Err(IoError::InvalidData(PROBE_PANIC)));
                    outstanding -= 1;
                    done += 1;
                    if matches!(
                        r,
                        Err(IoError::Net {
                            kind: NetErrorKind::Cancelled,
                            ..
                        })
                    ) {
                        // Jeton du résolveur levé (fermeture de la session) : contrôle arrêté.
                        return false;
                    }
                    self.handle(t, i, r);
                    self.advance(share + (1.0 - share) * fraction(done, total) * 0.999);
                }
                Err(RecvTimeoutError::Timeout) => {}
                // Plus aucun fil : les sondages restants sont perdus, contrôle arrêté.
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }
}

/// Playlists médias distinctes à contrôler : variantes (dans l'ordre du maître), puis rendus.
fn targets(m: &OttManifest, opts: &ControlOptions) -> Vec<Target> {
    // Playlist (adresse) → cible.
    let mut seen: HashMap<usize, usize> = HashMap::new();
    let mut out: Vec<Target> = Vec::new();
    let mut add = |which: VariantRef, playlist: &Arc<MediaPlaylist>, video: bool, heads: bool| {
        let key = Arc::as_ptr(playlist) as usize;
        if let Some(&t) = seen.get(&key) {
            // Playlist déjà sondée : une variante de plus sous la cible d'une variante.
            if let (VariantRef::Variant(n), Some(_)) = (which, out[t].variant_id()) {
                out[t].also.push(n);
            }
            return;
        }
        seen.insert(key, out.len());
        let (seg_inits, plans) = inits_of(playlist);
        let inits = plans
            .into_iter()
            .map(|p| {
                Arc::new(InitSlot {
                    url: p.uri,
                    byterange: p.byterange,
                    info: OnceLock::new(),
                })
            })
            .collect();
        let listed = playlist.segments.len();
        let mean = if listed == 0 {
            0.0
        } else {
            playlist.segments.iter().map(|s| s.duration).sum::<f64>() / real(listed as u64)
        };
        out.push(Target {
            which,
            playlist: Arc::clone(playlist),
            recon: None,
            video,
            heads,
            independent: m.independent_segments || playlist.independent_segments,
            mean_duration: mean,
            remaining: 0,
            peak: None,
            bits: 0.0,
            secs: 0.0,
            head_full: None,
            head_codec: None,
            also: Vec::new(),
            seg_inits,
            inits,
            finished: false,
        });
    };
    for (v, pl) in m.variants.iter().zip(&m.variant_playlists) {
        if opts.only.is_some_and(|n| n != v.id) {
            continue;
        }
        let Some(pl) = pl else { continue };
        let video = is_video(v);
        // Tête lisible : claire, ou `SAMPLE-AES` (en-têtes et jeux de paramètres en clair).
        let clear = v
            .encryption
            .as_ref()
            .is_none_or(|k| k.method == "SAMPLE-AES");
        add(VariantRef::Variant(v.id), pl, video, video && clear);
    }
    if opts.only.is_none() {
        for (r, pl) in m.renditions.iter().zip(&m.rendition_playlists) {
            if let Some(pl) = pl {
                add(VariantRef::Rendition(r.id), pl, false, false);
            }
        }
    }
    out
}

/// Mesure de [`AlignmentTable`] : colonne, 1er PTS et durée d'image.
type Cell = (usize, i64, Option<i64>);

/// Table d'alignement entre variantes, tenue par l'état de manifeste du moteur (Tâche 14) à
/// partir des [`ControlEvent::Alignment`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlignmentTable {
    /// Une colonne par playlist média vidéo distincte : sa 1re variante, ordre du maître.
    pub variants: Vec<u32>,
    /// Autres variantes de la playlist de chaque colonne (même playlist : mêmes mesures).
    pub shared: Vec<Vec<u32>>,
    /// Variante de base.
    pub base: u32,
    /// Colonne de chaque variante (celles de `variants` et de `shared`).
    columns: HashMap<u32, usize>,
    /// Colonne de base de chaque colonne.
    bases: Vec<Option<usize>>,
    /// Mesures de chaque séquence, dans l'ordre des colonnes : les groupes de Period différentes
    /// n'ont aucune séquence commune.
    cells: BTreeMap<u64, Vec<Cell>>,
    /// Débuts déduits des segments absents d'une base (séquence, colonne) : jamais montrés comme
    /// mesurés, ils servent aux écarts des autres colonnes.
    placed: HashMap<(u64, usize), i64>,
    /// Durée d'image mesurée de chaque variante (la 1re connue).
    frames: Vec<Option<i64>>,
    /// Séquences listées par la playlist de la base (au-delà : reconstitué).
    listed: Option<(u64, u64)>,
}

/// Ligne de [`AlignmentTable::rows`] : une séquence, une valeur par variante de
/// [`AlignmentTable::variants`].
#[derive(Debug, Clone, PartialEq)]
pub struct AlignmentRowData {
    pub seq: u64,
    /// Hors de la fenêtre listée par la playlist de la base.
    pub reconstructed: bool,
    /// 1er PTS en secondes.
    pub starts_s: Vec<Option<f64>>,
    /// Écart au début du segment de la base, en ms.
    pub offsets_ms: Vec<Option<f64>>,
    pub out_of_tolerance: Vec<bool>,
}

impl AlignmentTable {
    /// Table vide d'une colonne par variante de `variants` (ordre du maître), écarts comptés
    /// depuis `base`.
    #[must_use]
    pub fn new(variants: Vec<u32>, base: u32) -> AlignmentTable {
        let at = variants.iter().position(|&v| v == base);
        AlignmentTable {
            bases: vec![at; variants.len()],
            frames: vec![None; variants.len()],
            shared: vec![Vec::new(); variants.len()],
            columns: variants.iter().enumerate().map(|(k, &v)| (v, k)).collect(),
            variants,
            base,
            cells: BTreeMap::new(),
            placed: HashMap::new(),
            listed: None,
        }
    }

    /// Table vide de variantes comparées par groupe (DASH : Representations vidéo d'un même
    /// `AdaptationSet`), la 1re de chaque groupe étant sa base. `base` est celle du 1er groupe.
    #[must_use]
    pub fn grouped(groups: Vec<Vec<u32>>) -> AlignmentTable {
        let mut bases = Vec::new();
        for g in &groups {
            let first = bases.len();
            bases.extend(g.iter().map(|_| Some(first)));
        }
        let variants: Vec<u32> = groups.into_iter().flatten().collect();
        let base = variants.first().copied().unwrap_or(0);
        AlignmentTable {
            bases,
            ..AlignmentTable::new(variants, base)
        }
    }

    /// Prend `variant` pour base de son groupe ; sans effet si elle n'est pas dans la table.
    pub fn set_base(&mut self, variant: u32) {
        let Some(k) = self.column(variant) else {
            return;
        };
        let old = self.bases[k];
        if old.is_some_and(|b| self.variants[b] == self.base) {
            self.base = self.variants[k];
        }
        for b in self.bases.iter_mut().filter(|b| **b == old) {
            *b = Some(k);
        }
    }

    /// Variante de base de chaque colonne (elle-même sans base connue).
    #[must_use]
    pub fn column_bases(&self) -> Vec<u32> {
        let of = |(k, b): (usize, &Option<usize>)| self.variants[b.unwrap_or(k)];
        self.bases.iter().enumerate().map(of).collect()
    }

    /// Débuts déduits (`seq`, début) des segments absents de `variant`, base de son groupe.
    pub fn place_base(&mut self, variant: u32, placed: Vec<(u64, i64)>) {
        if let Some(k) = self.column(variant) {
            let at = placed.into_iter().map(|(seq, p)| ((seq, k), p));
            self.placed.extend(at);
        }
    }

    /// Colonne de la variante `variant` (la sienne, ou celle de la playlist qu'elle partage).
    #[must_use]
    pub fn column(&self, variant: u32) -> Option<usize> {
        self.columns.get(&variant).copied()
    }

    /// Table des variantes vidéo de `m` (celles que le contrôle sonde), base = 1re dont la tête
    /// est lisible ; `None` sans variante vidéo lisible.
    #[must_use]
    pub fn from_manifest(m: &OttManifest) -> Option<AlignmentTable> {
        let ts = targets(m, &ControlOptions::default());
        let video: Vec<&Target> = ts
            .iter()
            .filter(|t| t.video && t.variant_id().is_some())
            .collect();
        let base = video.iter().find(|t| t.heads)?;
        let mut table = AlignmentTable::new(
            video.iter().filter_map(|t| t.variant_id()).collect(),
            base.variant_id()?,
        );
        for (k, t) in video.iter().enumerate() {
            for &v in &t.also {
                table.columns.insert(v, k);
            }
            table.shared[k].clone_from(&t.also);
        }
        table.listed = base
            .playlist
            .segments
            .first()
            .zip(base.playlist.segments.last())
            .map(|(a, b)| (a.seq, b.seq));
        Some(table)
    }

    /// 1er PTS (et durée d'image) mesuré du segment `seq` de `variant` ; une variante hors de
    /// la table est ignorée.
    pub fn record(
        &mut self,
        seq: u64,
        variant: u32,
        first_pts: Option<i64>,
        frame_duration: Option<i64>,
    ) {
        let Some(k) = self.column(variant) else {
            return;
        };
        let row = self.cells.entry(seq).or_default();
        let at = row.binary_search_by_key(&k, |c| c.0);
        match (first_pts, at) {
            (Some(p), Ok(i)) => row[i] = (k, p, frame_duration),
            (Some(p), Err(i)) => row.insert(i, (k, p, frame_duration)),
            (None, Ok(i)) => {
                row.remove(i);
            }
            (None, Err(_)) => {}
        }
        if self.frames[k].is_none() {
            self.frames[k] = frame_duration;
        }
    }

    /// Numéros de séquence connus.
    #[must_use]
    pub fn len(&self) -> u32 {
        u32::try_from(self.cells.len()).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Écarts à la variante de base (ms) et hors tolérance, pour `tolerance_ms` (0 = demi-durée
    /// d'image mesurée, à défaut 20 ms) : `count` séquences à partir du rang `from`.
    #[must_use]
    pub fn rows(&self, from: u32, count: u32, tolerance_ms: f64) -> Vec<AlignmentRowData> {
        self.cells
            .iter()
            .skip(from as usize)
            .take(count as usize)
            .map(|(&seq, measured)| {
                let mut row = vec![None; self.variants.len()];
                for &(k, p, f) in measured {
                    row[k] = Some((p, f));
                }
                let offsets_ms: Vec<Option<f64>> = row
                    .iter()
                    .zip(&self.bases)
                    .map(|(c, b)| {
                        let b = (*b)?;
                        let b = match row[b] {
                            Some((p, _)) => p,
                            None => *self.placed.get(&(seq, b))?,
                        };
                        c.map(|(p, _): (i64, Option<i64>)| ticks_ms(ts_diff(p, b)))
                    })
                    .collect();
                let out_of_tolerance = offsets_ms
                    .iter()
                    .enumerate()
                    .map(|(k, o)| {
                        o.is_some_and(|o| {
                            let tol = if tolerance_ms > 0.0 {
                                tolerance_ms
                            } else {
                                row[k]
                                    .and_then(|(_, f)| f)
                                    .or(self.frames[k])
                                    .or_else(|| self.bases[k].and_then(|b| self.frames[b]))
                                    .map_or(DEFAULT_ALIGN_TOLERANCE_MS, |d| ticks_ms(d) / 2.0)
                            };
                            o.abs() > tol
                        })
                    })
                    .collect();
                AlignmentRowData {
                    seq,
                    reconstructed: self.listed.is_some_and(|(a, b)| seq < a || seq > b),
                    starts_s: row
                        .iter()
                        .map(|c| c.map(|(p, _)| ticks_ms(p) / 1000.0))
                        .collect(),
                    offsets_ms,
                    out_of_tolerance,
                }
            })
            .collect()
    }
}

/// Messages de cohérence au plus par contrôle et par genre (entrée hostile : une section
/// SCTE-35 par paquet).
const MAX_COHERENCE_MESSAGES: usize = ma_hls::MAX_FINDINGS_PER_MESSAGE;

/// Ajoute à `out` au plus [`MAX_COHERENCE_MESSAGES`] messages de `found`, puis, s'il en reste,
/// un `hls-findings-capped` (information) pour `id` avec le nombre d'écartés.
fn capped(out: &mut Vec<Message>, found: impl Iterator<Item = Message>, id: &str) {
    let mut found = found;
    out.extend(found.by_ref().take(MAX_COHERENCE_MESSAGES));
    let omitted = found.count() as u64;
    if omitted > 0 {
        out.push(
            Message::new(
                &ma_hls::messages::HLS_FINDINGS_CAPPED,
                Severity::Info,
                Family::Hls,
                EVENTS_SUB_FAMILY,
            )
            .param("message", Param::Text(id.to_owned()))
            .param("omitted", Param::UInt(omitted)),
        );
    }
}

/// Cohérence entre les événements déclarés dans la playlist et les sections SCTE-35 des
/// segments (décision 7, `SEG.EVENT.03`), faite à la fin de l'indexation de la variante (ou à
/// son arrêt), sur le fil de l'index, par le lecteur TS de la variante : jamais pour une
/// variante non analysée. Écrite comme un lot de l'analyse `RunKind::Manifest` courante de la
/// base (commencée et close ici s'il n'y en a pas) :
///
/// - `hls-cue-without-scte35` (avertissement) : une `EXT-X-CUE-OUT` ou un `SCTE35-OUT` sur le
///   segment k sans section SCTE-35 dans les segments k − 1 à k, alors que la variante a un PID
///   SCTE-35 ;
/// - `hls-scte35-not-declared` (information) : une section SCTE-35 dans le segment k sans balise
///   d'événement du manifeste dans k − 1 à k (un message par segment, à sa 1re section).
///
/// Seuls comptent les segments **examinés** : lus (`Read` ou `Cached`, jamais `Missing` ni
/// `Unread`) et entièrement avant `indexed`, la position atteinte par l'indexation (la fin de la
/// ressource virtuelle à la fin de la passe, le dernier point de contrôle à son arrêt). Une
/// coupure n'est signalée que si son segment et le précédent (s'il existe) l'ont été.
///
/// Au plus [`MAX_COHERENCE_MESSAGES`] messages de chaque genre ; au-delà, un
/// `hls-findings-capped` (information) par genre, avec le nombre d'écartés. Sections : positions
/// relevées par l'indexation (`Store::event_offsets`), placées dans les segments par la table.
///
/// # Errors
/// Celles de la base (`Discarded`, `WriterStopped`, `WriterFailed`, `Sqlite`).
pub(crate) fn coherence(
    ott: &OttMedia,
    store: &Arc<Store>,
    indexed: u64,
) -> Result<(), StoreError> {
    let (Some(table), Some(which)) = (&ott.table, ott.variant) else {
        return Ok(());
    };
    let Ok((media, _)) = playlist_of(&ott.manifest, which) else {
        return Ok(());
    };
    // Tout ce que la passe a envoyé (unités, événements) est validé avant la lecture.
    store.flush()?;
    let scte: Vec<u16> = store
        .tracks()?
        .into_iter()
        .filter(|t| t.kind == TrackKind::Scte35)
        // Variante en TS : ses pistes sont des PID (13 bits) ; une clé plus large (piste d'un
        // MP4) n'a pas de section SCTE-35 à relever et est ignorée, sans panique.
        .filter_map(|t| u16::try_from(t.pid).ok())
        .collect();
    // Segment → 1re section (position, PID).
    let mut sections: BTreeMap<u32, (u64, u16)> = BTreeMap::new();
    for &pid in &scte {
        for offset in store.event_offsets(ReadLane::Analysis, u32::from(pid))? {
            if let Some(k) = table.locate(offset) {
                let e = sections.entry(k).or_insert((offset, pid));
                if offset < e.0 {
                    *e = (offset, pid);
                }
            }
        }
    }
    let declared = declared_tags(&media, table);
    let examined = |k: u32| {
        k < table.len()
            && matches!(
                table.row(k).state,
                SegmentState::Read | SegmentState::Cached
            )
            && table.fixed(k).virt.end <= indexed
    };
    let near = |set: &dyn Fn(u32) -> bool, k: u32| set(k) || k.checked_sub(1).is_some_and(set);
    let playlist = playlist_name(which);
    let uri = |k: u32| Param::Text(shown_url(&table.fixed(k).url));
    let message = |def: &'static MsgDef, severity, k: u32| {
        Message::new(def, severity, Family::Hls, EVENTS_SUB_FAMILY)
            .param("number", Param::UInt(u64::from(k)))
            .param("segment", Param::UInt(u64::from(k)))
            .param("uri", uri(k))
    };
    let mut msgs = Vec::new();
    if !scte.is_empty() {
        let has = |k: u32| sections.contains_key(&k);
        let found = declared
            .outs
            .iter()
            .filter(|&&(k, _)| examined(k) && (k == 0 || examined(k - 1)) && !near(&has, k));
        capped(
            &mut msgs,
            found.map(|&(k, line)| {
                message(&HLS_CUE_WITHOUT_SCTE35, Severity::Warning, k).at_manifest(&playlist, line)
            }),
            HLS_CUE_WITHOUT_SCTE35.id,
        );
    }
    let tagged = |k: u32| declared.any.contains(&k);
    capped(
        &mut msgs,
        sections
            .iter()
            .filter(|&(&k, _)| !near(&tagged, k))
            .map(|(&k, &(offset, pid))| {
                message(&HLS_SCTE35_NOT_DECLARED, Severity::Info, k)
                    .at(offset)
                    .pid(pid)
            }),
        HLS_SCTE35_NOT_DECLARED.id,
    );
    write_coherence(store, msgs)
}

/// Écrit les messages de cohérence `msgs` dans l'analyse `RunKind::Manifest` courante de la base,
/// commencée et close ici s'il n'y en a pas.
///
/// # Errors
/// Celles de la base (`Discarded`, `WriterStopped`, `WriterFailed`, `Sqlite`).
pub(crate) fn write_coherence(store: &Arc<Store>, msgs: Vec<Message>) -> Result<(), StoreError> {
    if msgs.is_empty() {
        return Ok(());
    }
    let (run, began) = match store.current_run(RunKind::Manifest) {
        Some(run) => (run, false),
        None => (
            store.begin_run(RunKind::Manifest, "coherence".to_owned(), 0)?,
            true,
        ),
    };
    let mut sink = store.message_sink_in(run);
    for m in msgs {
        sink.push(m);
    }
    sink.flush()?;
    if began {
        store.end_run(run, RunStatus::Complete)?;
        store.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_codecs_are_parsed() {
        assert_eq!(
            declared_video("mp4a.40.2, avc1.64001F"),
            Some((Codec::H264, Some((0x64, 0x1F))))
        );
        assert_eq!(
            declared_video("hvc1.2.4.L120.90"),
            Some((Codec::Hevc, Some((2, 120))))
        );
        assert_eq!(
            declared_video("hev1.A1.6.H93.B0"),
            Some((Codec::Hevc, Some((1, 93))))
        );
        assert_eq!(declared_video("avc1.é4001"), Some((Codec::H264, None)));
        assert_eq!(declared_video("mp4v.61"), Some((Codec::Mpeg2, None)));
        assert_eq!(declared_video("vp09.00.10.08,mp4a.40.2"), None);
        assert_eq!(fourcc(Codec::Mpeg2), "mp2v");
    }

    /// Au-delà de la borne de cohérence : un seul `hls-findings-capped` avec le nombre d'écartés.
    #[test]
    fn coherence_cap_is_reported() {
        let one = || {
            Message::new(
                &HLS_SCTE35_NOT_DECLARED,
                Severity::Info,
                Family::Hls,
                EVENTS_SUB_FAMILY,
            )
        };
        let mut out = Vec::new();
        capped(
            &mut out,
            (0..MAX_COHERENCE_MESSAGES + 7).map(|_| one()),
            "x",
        );
        assert_eq!(out.len(), MAX_COHERENCE_MESSAGES + 1);
        let last = out.last().unwrap();
        assert_eq!(last.id, "hls-findings-capped");
        assert!(last.params.contains(&("omitted", Param::UInt(7))));
        let mut out = Vec::new();
        capped(&mut out, (0..MAX_COHERENCE_MESSAGES).map(|_| one()), "x");
        assert_eq!(out.len(), MAX_COHERENCE_MESSAGES);
    }

    #[test]
    fn default_options() {
        let o = ControlOptions::default();
        assert!(o.reconstruct_live && o.only.is_none() && o.align_tolerance_ms == 0.0);
    }

    /// Aucun fil de sondage (refusés par le système) : contrôle arrêté sans conclure, ni
    /// segment déclaré injoignable à tort, ni progression 1.
    #[test]
    fn no_probe_thread_stops_without_false_results() {
        use crate::FsResolver;
        let mut spec = ma_testkit::hls::HlsSpec::new("ts_ref", 2, 3);
        for v in &mut spec.variants {
            v.bandwidth = 50_000_000;
        }
        let fx = ma_testkit::hls::HlsFixture::build(&spec);
        let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
        let m = super::super::open_manifest(
            &Location::File(fx.dir().join(fx.master())),
            &resolver,
            &AtomicBool::new(false),
        )
        .unwrap();
        let mut events = Vec::new();
        ManifestControl::run_threads(
            &m,
            &ControlOptions::default(),
            &resolver,
            &AtomicBool::new(false),
            &mut |e| events.push(e),
            0,
        );
        assert!(
            !events.iter().any(|e| matches!(e, ControlEvent::Message(_))),
            "{events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ControlEvent::Progress(p) if *p >= 1.0))
        );
        // Avec ses fils : le même contrôle conclut.
        let mut done = false;
        ManifestControl::run(
            &m,
            &ControlOptions::default(),
            &resolver,
            &AtomicBool::new(false),
            &mut |e| done |= matches!(e, ControlEvent::Progress(p) if p >= 1.0),
        );
        assert!(done);
    }

    /// Groupes d'`AdaptationSet` : chacun a sa base, aucun écart d'un groupe à l'autre.
    #[test]
    fn grouped_table_has_one_base_per_group() {
        let mut t = AlignmentTable::grouped(vec![vec![0, 2], vec![1, 3], vec![4]]);
        assert_eq!((t.variants.as_slice(), t.base), (&[0, 2, 1, 3, 4][..], 0));
        let period = 1u64 << 32;
        for (seq, variant, pts) in [
            (0, 0, 0),
            (0, 2, 18_000),
            (0, 1, 90_000),
            (0, 3, 90_000),
            (period, 4, 0),
        ] {
            t.record(seq, variant, Some(pts), Some(3_600));
        }
        let rows = t.rows(0, 10, 0.0);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].offsets_ms,
            [Some(0.0), Some(200.0), Some(0.0), Some(0.0), None]
        );
        assert_eq!(rows[0].out_of_tolerance, [false, true, false, false, false]);
        assert_eq!(rows[1].offsets_ms, [None, None, None, None, Some(0.0)]);
        // Base du 1er groupe illisible : la suivante la remplace, dans ce groupe seulement.
        t.set_base(2);
        assert_eq!(t.base, 2);
        assert_eq!(
            t.rows(0, 1, 0.0)[0].offsets_ms,
            [Some(-200.0), Some(0.0), Some(0.0), Some(0.0), None]
        );
        t.set_base(9);
        t.set_base(0);
        // Mesure retirée.
        t.record(0, 2, None, None);
        assert_eq!(t.rows(0, 1, 0.0)[0].offsets_ms[1], None);
        assert!(AlignmentTable::grouped(Vec::new()).is_empty());
    }

    #[test]
    fn unknown_variant_is_ignored_by_the_table() {
        let mut t = AlignmentTable::new(vec![0], 0);
        t.record(1, 7, Some(0), None);
        assert!(t.is_empty());
        t.record(1, 0, Some(0), Some(1800));
        assert_eq!(t.rows(0, 5, 0.0)[0].offsets_ms, vec![Some(0.0)]);
    }
}
