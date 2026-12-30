//! Fichier BMFF ouvert ([`BmffMedia`]) et sa passe d'indexation (fil `ma-index`).
//!
//! # Passe d'indexation (PERF.MP4.OPEN.01, PERF.INDEX.02)
//!
//! 1. **Premier niveau** : en-têtes seulement (la tête de la ressource, déjà lue à l'ouverture,
//!    sert d'abord), jusqu'au `moov`, lu **entier** en une lecture (au plus
//!    `Limits::max_box_bytes`, sinon constat `mp4-box-read-limit`) ; le `mdat` n'est jamais lu
//!    en entier, même distant et le `moov` en fin de fichier.
//! 2. **Film et tables** (`ma-bmff`, sur ces octets gardés : aucune autre lecture) : pistes,
//!    entrées d'échantillon, puis les tables de chaque piste vidéo ([`ma_bmff::SampleTables`],
//!    parcourues sans former la liste ; budget d'échantillons commun au film) ; les octets du
//!    `moov` sont alors lâchés. Constats de `ma-bmff` (arbre, film, tables) versés au flux de
//!    messages. Une vidéo de codec non pris en charge (`av01`, `vp09`…) est listée sans piste
//!    vidéo, message `mp4-codec-unsupported` (information) ; chaque piste chiffrée, quelle qu'elle
//!    soit, donne un avertissement `mp4-encrypted` (schéma, KID par défaut, systèmes des `pssh`
//!    du `moov` ; MP4.ENC.01). Au plus [`MAX_VIDEO_TRACKS`] vidéos sont indexées, celles en
//!    clair d'abord ; les suivantes sont listées de même (`mp4-video-tracks-limit`,
//!    avertissement).
//! 3. **Têtes des échantillons vidéo** ([`super::head`]) ; une vidéo **chiffrée** n'en a aucune
//!    lue : ses images viennent des tables seules (point d'accès d'après `stss` ou les drapeaux
//!    du fragment, type d'image non lu), elle n'a ni source d'AU ni accès à la syntaxe. Sinon :
//!    séries d'échantillons voisins d'un même morceau lues en une lecture (en distant, têtes
//!    séparées de plus de 64 Kio lues à part, Ruling 18), converties en Annex B et passées au
//!    découpeur de `ma-es` ; chaque frontière d'AU est rapportée à l'échantillon où elle
//!    commence. Aucun octet d'un échantillon audio n'est lu. Les jeux de l'entrée ne sont donnés
//!    au découpeur que quand l'entrée active change ou que des jeux lus dans le flux les ont
//!    remplacés (le type d'image et le point d'accès n'en dépendent pas) ; la lecture d'une AU
//!    les insère devant tout point d'accès. Une vidéo dont une entrée est chiffrée est traitée
//!    tout entière comme chiffrée ; une vidéo en clair qu'un nouvel init chiffre garde ses images en
//!    clair, les suivantes ne sont pas indexées (`mp4-init-change-track`, raison `encrypted`).
//! 4. **Fenêtre** : seuls les échantillons de la lecture anticipée ([`AHEAD`] pour la vidéo ;
//!    pour les pistes non vidéo, part égale d'un budget commun, [`others_ahead`], mémoire rendue
//!    après vidage) et les entrées en attente de publication sont en mémoire (Rulings 19, 23).
//! 5. **Fin de fichier** : un échantillon qui dépasse la fin de la ressource (fichier coupé)
//!    arrête la piste là, constat `mp4-samples-beyond-file` ; les images qui précèdent restent.
//!    Variante : un échantillon qui dépasse la fin de son **segment** (coupé à l'origine) est
//!    écarté, constat `mp4-samples-beyond-segment` ; ses octets seraient ceux du segment
//!    suivant, où la piste continue.
//! 6. **Publication progressive** : un 1er lot dès 64 images ([`FIRST_BATCH`]), ensuite toutes
//!    les [`PUBLISH_EVERY`] (cadence de l'index TS) ou dès [`MAX_PENDING`] entrées en attente ;
//!    jeux de paramètres (table `param_sets`, offset du NAL dans le fichier, ou de la boîte
//!    `avcC`/`hvcC` pour un jeu inséré ; au plus [`MAX_PARAM_ROWS`] lignes et
//!    [`MAX_PARAM_BYTES`] octets par piste, `mp4-param-sets-limit`) envoyés avant les images qui
//!    les citent ; contrôle de l'identité de la ressource à la fin.
//!
//! L'avancement compte les échantillons vidéo traités, rapportés à la taille du fichier.
//!
//! # Film fragmenté (fMP4, CMAF ; MP4.PARSE.03)
//!
//! Forme reconnue à l'ouverture (`mvex`) : l'arbre du film n'est lu que jusqu'au `moov`. Les
//! fragments sont ensuite lus un à un (`ma_bmff::FragmentReader`, depuis le début du fichier :
//! chemins des constats justes ; en distant, en-têtes lus par blocs de
//! [`FRAGMENT_READ_AHEAD`] octets). Après chaque fragment : sa ligne est publiée
//! ([`FragmentList`], au plus `BmffReader::max_fragments` lignes, puis `mp4-too-many-fragments`,
//! l'indexation continuant), ses échantillons sont versés aux pistes (numéro de fragment en
//! morceau, période en cours), puis chaque piste vidéo traite ce qui est devenu traitable et les
//! autres pistes suivent la vidéo la plus avancée. Toutes les pistes avancent ensemble ; la 1re
//! publication n'attend pas [`FIRST_BATCH`] images.
//!
//! - **Lecture anticipée** : le dernier échantillon connu d'une piste attend le fragment suivant
//!   (`Ahead::processable`) ; la fenêtre des rangs de présentation est faite des échantillons déjà
//!   lus (au plus [`AHEAD`]). Un réordonnancement qui dépasse le fragment suivant sans qu'aucun
//!   échantillon connu ne le trahisse (motif `M, X ≥ M, Y < M` coupé après X : structure
//!   anormale) est signalé comme dans un MP4 (`mp4-presentation-order`, avec la plus courte
//!   lecture anticipée vue en fenêtre). Pour un fichier courant, même coupé au milieu des GOP,
//!   images, PTS, types et alignement sont ceux du MP4 d'origine.
//! - **Temps de décodage** : un fragment sans `tfdt` continue les tables du `moov` de sa piste
//!   (`FragmentReader::seed_dts`, ISO 14496-12).
//! - **Contrôles** (MP4.CHECK.05 à 07) : chaque fragment, les boîtes qui suivent le dernier et
//!   la fin de lecture passent par `ma_bmff::FragmentChecker` (CMAF d'après les marques du
//!   `ftyp`) ; une nouvelle période (discontinuité déclarée) réamorce la suite des `tfdt` et des
//!   `mfhd` (décision 8). Un init CMAF à échantillons est signalé après les tables.
//! - **Film sans `mvex`** : des `moof` de premier niveau sont signalés
//!   (`mp4-fragments-without-mvex`) ; seules les tables du `moov` sont indexées.
//! - **Périodes** : une nouvelle période s'ouvre au 1er fragment dont la plage contient ou suit
//!   un offset des discontinuités déclarées (`Discontinuities`, vide pour un fichier).
//! - **Mémoire** : les échantillons d'un fragment (au plus `Limits::max_fragment_samples`, coupe
//!   `mp4-sample-limit`) sont en mémoire le temps de leur traitement, déplacés vers les pistes,
//!   jamais copiés ; une piste non vidéo qui devance la vidéo de plus de [`FOLLOW_BACKLOG`]
//!   échantillons, et les plus chargées quand la somme des arriérés de toutes les pistes non
//!   vidéo dépasse [`FOLLOW_TOTAL_BACKLOG`], sont publiées sans attendre la vidéo, sans effet sur
//!   les statuts d'alignement (l'horizon d'une piste reste le minimum de sa fenêtre).
//! - **Forme affichée** : juste seulement une fois le `moov` lu (`mvex` seul fait un film
//!   fragmenté : `mvex` hors de la tête, ou `moof` vu dans la tête sans `mvex`) ; avant, forme vue
//!   dans la tête.
//!
//! # Fragment seul (MP4.FRAG.01, Tâche 16)
//!
//! Tête sans `moov` avant le 1er `moof` (`BmffKind::Fragment`) : un `moov` de premier niveau
//! trouvé avant le 1er `moof` au-delà de la tête (en-têtes seuls) fait lire un film ; sinon les
//! fragments sont lus sans film (`FragmentReader::new(None)`, `FragmentChecker::new(None, _)`),
//! liste des fragments et événements publiés (rangés sans image), aucune vidéo par défaut, puis
//! `FragmentOnly` et `mp4-fragment-no-init` (information). Le fichier s'ouvre sans image
//! (`opens_without_video`). Une variante dont la tête est un fragment (init absent) garde le
//! chemin du film.
//!
//! # Fermeture
//!
//! Comme les autres lecteurs : `close` annule la passe sans l'attendre et supprime la base ; les
//! sources d'AU gardent la base vivante tant qu'elles vivent.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_bmff::messages::MP4_BOX_TRUNCATED;
use ma_bmff::{
    Boundary, BoxState, ByteSource, CodecConfig, EventSample, Finding, Fragment, FragmentChecker,
    FragmentReader, Limits, ReadError, Sample, SampleBudget, SampleTables, Timeline, Track,
    parse_event_sample, parse_movie, read_tree, sample_tables, to_90k, top_level,
};
use ma_core::{
    Alignment, AuSource, Codec, Discontinuities, Family, Message, MessageSink, Param, PictureType,
    Progress, Severity, TrackKind, Unit,
};
use ma_es::{
    AuBoundary, AuFramer, AuMeta, ContainerHdr, EsEvent, FramerOptions, RapClass, SyntaxLevel,
};
use ma_io::{
    BlockCache, CacheConfig, IoError, Locality, NetErrorKind, ReadAt, Source, SourceHealth,
};
use ma_store::{
    MAX_UNIT_TICKS, ReadLane, RunId, RunKind, RunStatus, Store, StoreError, TrackRow, Workspace,
};
use ma_ts::{BytePos, IndexError, SyntaxEvents};

use super::align::frame_at_time;
use super::bytes::BmffBytes;
use super::declared::{DeclSeen, DeclaredChecker, DeclaredOptions, ParamAt, ParamSeen};
use super::events::{
    EventNotice, MAX_EVENT_BYTES, MAX_EVENT_SAMPLE, MAX_MP4_EVENTS, MAX_UNSETTLED, Mp4Events,
    emsg_time,
};
use super::fragment_only::{FragmentOnly, MAX_LONE_TRACKS, suggest_for};
use super::fragments::{FragmentList, FragmentRow};
use super::head::{EntryConf, MAX_HEAD_UNITS, Span, head_of, run_end, window_end};
use super::index::{BmffIndex, BmffSample, EntryBuilder, MAX_PENDING, TrackConf};
use super::pass::BmffFile;
use super::reader::{BmffKind, BmffReader};
use super::report::{TrackNames, to_message};
use super::source::BmffAuSource;
use super::tracks::{EventTrack, Follower, OtherPlan, classify};
use crate::buffers::BuffersAnalysis;
use crate::check::SyntaxAnalysis;
use crate::es_file::{Direct, PANICKED, Sinks, Worker, read_full};
use crate::messages::{
    MP4_CODEC_UNSUPPORTED, MP4_ENCRYPTED, MP4_EVENT_BYTES_CAPPED, MP4_EVENT_SAMPLE_INVALID,
    MP4_EVENT_SAMPLE_TOO_LARGE, MP4_EVENTS_CAPPED, MP4_EVENTS_UNSETTLED, MP4_FRAGMENT_NO_INIT,
    MP4_FRAGMENTS_WITHOUT_MVEX, MP4_HEAD_UNITS_LIMIT, MP4_INIT_CHANGE_TRACK, MP4_NO_VIDEO,
    MP4_PARAM_SETS_LIMIT, MP4_PRESENTATION_ORDER, MP4_SAMPLE_ENTRY_INVALID,
    MP4_SAMPLES_BEYOND_FILE, MP4_SAMPLES_BEYOND_SEGMENT, MP4_TOO_MANY_FRAGMENTS,
    MP4_TRACK_ID_DUPLICATE, MP4_TRACK_ORDER, MP4_VIDEO_TRACKS_LIMIT, RECOVERY_UNRESOLVED,
};
use crate::ott::{InbandCheck, LostSegments, OttMedia, SegmentTable, write_coherence};
use crate::readers::{IndexOnly, after_wait, background, first_frame, index_error, syntax_level};
use crate::registry::{
    AlignError, FormatKind, FrameInfo, Input, Location, MediaFile, OpenError, VideoTrack,
};
use crate::syntax::SyntaxAccess;
use crate::timing::TimingAnalysis;

/// Images du 1er lot publié.
pub(crate) const FIRST_BATCH: u32 = 64;
/// Intervalle entre deux publications après le 1er lot (celui de l'index TS).
pub(crate) const PUBLISH_EVERY: Duration = Duration::from_millis(100);
/// Échantillons lus d'avance dans les tables (fenêtre des rangs de présentation).
pub(crate) const AHEAD: usize = MAX_PENDING;
/// Octets poussés au plus par appel au découpeur (file d'événements vidée après chaque appel).
const PUSH_BLOCK: usize = 512;
/// Morceaux de tête gardés au plus pour situer les événements du découpeur.
const MAX_SPANS: usize = 4096;
/// Lignes de jeux de paramètres au plus par piste (S2).
pub(crate) const MAX_PARAM_ROWS: u64 = 65_536;
/// Octets de jeux de paramètres au plus par piste (S2).
pub(crate) const MAX_PARAM_BYTES: u64 = 64 << 20;
/// Échantillons traités entre deux vidages des événements et deux contrôles d'annulation.
const CHECK_EVERY: u64 = 64;
/// Octets d'échantillons d'événements lus entre deux vérifications de l'annulation.
const CHECK_EVENT_BYTES: u64 = 4 << 20;
/// Unités d'une piste non vidéo envoyées au plus par lot.
const FOLLOW_BATCH: usize = 4096;
/// Échantillons reçus d'avance au plus par une piste non vidéo d'un fMP4 avant d'être rendus sans
/// attendre la vidéo.
const FOLLOW_BACKLOG: usize = 16 * AHEAD;
/// Somme des arriérés de toutes les pistes non vidéo d'un fMP4 au plus (au-delà, les plus chargées
/// sont vidées sans attendre la vidéo).
const FOLLOW_TOTAL_BACKLOG: usize = 1 << 20;
/// Pistes vidéo indexées image par image au plus (ordre du `moov`) : chacune garde son état
/// (fenêtre de [`AHEAD`], entrées en attente, découpeur), et en fMP4 toutes avancent ensemble ;
/// les suivantes sont listées sans index d'images (`mp4-video-tracks-limit`, PERF.INDEX.02).
pub(crate) const MAX_VIDEO_TRACKS: usize = 16;
/// Entrées d'échantillon d'une piste vidéo au plus, celles des inits successifs d'une variante
/// comprises (entrées identiques partagées) ; au-delà, `mp4-init-change-track`.
pub(crate) const MAX_TRACK_ENTRIES: usize = 256;
/// Échantillons d'anticipation de toutes les pistes non vidéo ensemble (partagés à parts égales,
/// au plus [`AHEAD`] et au moins [`OTHER_AHEAD_MIN`] chacune) : mémoire bornée quel que soit le
/// nombre de pistes (PERF.INDEX.02).
const OTHERS_AHEAD: usize = 1 << 18;
/// Anticipation d'une piste non vidéo au moins.
const OTHER_AHEAD_MIN: usize = 256;
/// Lecture anticipée des en-têtes de fragments d'une ressource distante (une requête par
/// fragment en général).
const FRAGMENT_READ_AHEAD: usize = 64 << 10;
/// Avance des pistes non vidéo sur la vidéo indexée (ticks de 90 kHz) : de quoi couvrir la
/// dernière image publiée et la plus longue unité comptée par l'alignement.
const FOLLOW_LEAD: i64 = 2 * MAX_UNIT_TICKS;
/// Sous-familles des messages du lecteur BMFF (famille `Mp4`, celles de `ma_bmff::SubFamily`).
const STRUCTURE_SUB: &str = "Structure";
const SAMPLES_SUB: &str = "Samples";
const FRAGMENTS_SUB: &str = "Fragments";
/// Sous-famille des messages de la famille `Video` émis par le lecteur BMFF.
const VIDEO_SUB: &str = "mp4";
/// Identifiant (`IoError::InvalidData`) d'une lecture refusée par la structure du fichier.
const STRUCTURE: &str = "mp4-structure";

// ------------------------------------------------------------------ passe d'indexation

/// Erreur de lecture de `ma-bmff` vue par l'indexation : l'erreur de la source si elle est
/// connue.
fn read_error(bytes: &BmffBytes<'_>, e: &ReadError) -> IndexError {
    match e {
        ReadError::Cancelled => IndexError::Cancelled,
        ReadError::Io { .. } => IndexError::Io(
            bytes
                .take_error()
                .unwrap_or(IoError::InvalidData(STRUCTURE)),
        ),
        ReadError::Eof | ReadError::Invalid => IndexError::Io(IoError::InvalidData(STRUCTURE)),
    }
}

/// Init rencontré devant un fragment : début, offset et fin du `moov`, boîtes lues (de premier
/// niveau, `ftyp+free+moov`…).
struct InitAt {
    start: u64,
    moov_at: u64,
    moov_end: u64,
    boxes: String,
}

/// Segment de variante en cours de lecture des fragments.
struct SegCursor {
    /// Rang du segment (`None` : fichier, ou aucun encore).
    seg: Option<u32>,
    /// Le segment n'a pas encore rendu de fragment.
    first: bool,
    /// Début (instant de présentation) du segment : base des `emsg` version 0.
    start: Option<i64>,
}

impl Default for SegCursor {
    fn default() -> SegCursor {
        SegCursor {
            seg: None,
            first: true,
            start: None,
        }
    }
}

impl SegCursor {
    /// Fin de lecture pour `from` : variante, fin du segment (non vide) qui contient `from` ou
    /// le suit (`None` : plus aucun), le curseur passé à lui s'il change ; fichier, `len`.
    fn enter(&mut self, table: Option<&SegmentTable>, from: u64, len: u64) -> Option<u64> {
        let Some(t) = table else {
            return Some(len);
        };
        let i = t.segment_from(from)?;
        if self.seg != Some(i) {
            *self = SegCursor {
                seg: Some(i),
                ..SegCursor::default()
            };
        }
        Some(t.fixed(i).virt.end.min(len))
    }
}

/// Échantillons écartés d'un segment de variante parce qu'ils en dépassent la fin, par piste :
/// nombre et `moof` du 1er.
#[derive(Default)]
struct BeyondSegment {
    segment: Option<u32>,
    tracks: BTreeMap<u32, (u64, u64)>,
}

impl BeyondSegment {
    /// Retire de `trafs` (`moof` à l'octet `moof`) les échantillons qui dépassent `end`, la fin de
    /// leur segment ; seuls ceux des pistes de `declared` sont comptés (un segment peut citer autant
    /// de pistes inconnues qu'il a de `traf`). Les offsets croissent dans un `trun` : seule sa fin
    /// est retirée, le 1er échantillon de chacun reste le 1er.
    fn drop_from(
        &mut self,
        trafs: &mut [ma_bmff::Traf],
        moof: u64,
        end: u64,
        declared: &HashSet<u32>,
    ) {
        for t in trafs {
            let before = t.samples.len();
            t.samples
                .retain(|s| s.offset.saturating_add(u64::from(s.size)) <= end);
            let lost = (before - t.samples.len()) as u64;
            if lost > 0 && declared.contains(&t.track_id) {
                self.tracks.entry(t.track_id).or_insert((0, moof)).0 += lost;
            }
        }
    }
}

/// Échantillons des `traf` d'un fragment (période, numéro à partir de 1) déplacés vers les pistes
/// (jamais copiés) ; pour une vidéo, entrées d'échantillon rapportées à celles de la piste quand
/// un nouvel init en a ajouté (`VideoRun::entry_map`).
fn push_trafs(
    trafs: Vec<ma_bmff::Traf>,
    (period, chunk, segment): (u32, u32, Option<u32>),
    (runs, decl): (&mut [VideoRun<'_>], &mut DeclaredChecker),
    followers: &mut [Follower<'_>],
) {
    for traf in trafs {
        if let Some(vr) = runs
            .iter_mut()
            .find(|r| r.tp.conf.track_id == traf.track_id)
        {
            if vr.detached {
                continue;
            }
            // Vidéo indexée qui prend ces échantillons : le contrôleur garde leurs boîtes.
            if !vr.ahead.ended {
                decl.traf(chunk, segment, &traf);
            }
            let mut samples = traf.samples;
            if let Some(map) = &vr.entry_map {
                for s in &mut samples {
                    s.entry = s
                        .entry
                        .checked_sub(1)
                        .and_then(|k| map.get(k as usize).copied())
                        .unwrap_or(0);
                }
            }
            vr.ahead.push_fragment(samples, period, chunk, vr.timeline);
        } else if let Some(f) = followers
            .iter_mut()
            .find(|f| f.row.pid == traf.track_id && !f.detached)
        {
            let tl = f.timeline();
            f.ahead.push_fragment(traf.samples, period, chunk, tl);
        }
    }
}

/// Correspondance d'un nouvel init avec les pistes du film : `track_ID` de ses fragments ⇒
/// identifiant public de la piste qui les prend (celui du 1er init).
struct Routes {
    public: HashMap<u32, u32>,
    /// Identifiant d'aucune piste du film, donné aux `traf` qu'aucune ne prend.
    nobody: u32,
}

impl Routes {
    /// Met les `traf` de `frag` sous l'identifiant de la piste qui les prend.
    fn apply(&self, frag: &mut Fragment) {
        for t in &mut frag.trafs {
            t.track_id = self.public.get(&t.track_id).copied().unwrap_or(self.nobody);
        }
    }
}

/// Pistes du nouvel init `tracks` associées à celles du film (`runs`, `followers`) : `(rang dans
/// `tracks`, identifiant public)`. Vidéos : même `track_ID`, sinon la seule qui reste avec la
/// seule qui reste ; plusieurs candidates d'un côté ou de l'autre : aucune association. Pistes
/// audio : même règle. Autres pistes : même `track_ID`.
fn associate(
    tracks: &[Track],
    runs: &[VideoRun<'_>],
    followers: &[Follower<'_>],
) -> Vec<(usize, u32)> {
    fn pair(
        tracks: &[Track],
        pairs: &mut Vec<(usize, u32)>,
        ids: &[u32],
        admits: impl Fn(&Track) -> bool,
        lone: bool,
    ) {
        let mut left = Vec::new();
        for &id in ids {
            if pairs.iter().any(|p| p.1 == id) {
                continue;
            }
            let found = (0..tracks.len()).find(|&k| {
                tracks[k].track_id == id && admits(&tracks[k]) && pairs.iter().all(|p| p.0 != k)
            });
            match found {
                Some(k) => pairs.push((k, id)),
                None => left.push(id),
            }
        }
        let mut free =
            (0..tracks.len()).filter(|&k| admits(&tracks[k]) && pairs.iter().all(|p| p.0 != k));
        if lone
            && let [id] = left[..]
            && let (Some(k), None) = (free.next(), free.next())
        {
            pairs.push((k, id));
        }
    }
    let others = |admits: fn(TrackKind) -> bool| {
        followers
            .iter()
            .filter(move |f| admits(f.row.kind))
            .map(|f| f.row.pid)
    };
    let mut pairs = Vec::new();
    // Une vidéo du film d'un codec non lu est une candidate comme les autres.
    let videos: Vec<u32> = runs
        .iter()
        .map(|r| r.tp.conf.track_id)
        .chain(others(|k| k == TrackKind::VideoOther))
        .collect();
    pair(tracks, &mut pairs, &videos, |t| &t.handler == b"vide", true);
    let is_audio = |k: TrackKind| matches!(k, TrackKind::Audio(_));
    let audios: Vec<u32> = others(is_audio).collect();
    pair(
        tracks,
        &mut pairs,
        &audios,
        |t| is_audio(classify(t).0),
        true,
    );
    let rest: Vec<u32> = others(|_| true).collect();
    pair(tracks, &mut pairs, &rest, |_| true, false);
    pairs
}

/// Constat de continuité des fragments (suite des `tfdt`, des `mfhd`) : ceux qu'une
/// discontinuité non déclarée explique.
fn is_continuity(f: &Finding) -> bool {
    [
        ma_bmff::messages::MP4_TFDT_GAP.id,
        ma_bmff::messages::MP4_MFHD_NOT_INCREASING.id,
    ]
    .contains(&f.def.id)
}

/// `m` avec le contexte `segment` (segment de variante) s'il y en a un.
fn with_segment(m: Message, segment: Option<u32>) -> Message {
    match segment {
        Some(s) => m.param("segment", Param::UInt(u64::from(s))),
        None => m,
    }
}

/// `mp4-init-change-track` au nouvel init du `moov` à `moov_at` : la vidéo `track` change de codec
/// (`reason` : `codec`, information), ou une piste perd ses échantillons (`absent`,
/// `unsupported`, `encrypted`, `new`), les nouvelles entrées de son init (`entries`) ou change de
/// nature (`config`).
fn init_change_message(track: u32, reason: &str, moov_at: u64, segment: Option<u32>) -> Message {
    let severity = if reason == "codec" {
        Severity::Info
    } else {
        Severity::Warning
    };
    let m = Message::new(&MP4_INIT_CHANGE_TRACK, severity, Family::Mp4, STRUCTURE_SUB)
        .param("track", Param::UInt(u64::from(track)))
        .param("reason", Param::Text(reason.to_owned()))
        .param("limit", Param::UInt(MAX_TRACK_ENTRIES as u64))
        .at(moov_at);
    // Une piste qui n'est pas dans le film n'est pas une piste déclarée.
    let m = if reason == "new" {
        m
    } else {
        m.on_track(track)
    };
    with_segment(m, segment)
}

/// Offset et taille du 1er `moov` de premier niveau, d'après les en-têtes seuls (gardés).
fn find_moov(bytes: &mut BmffBytes<'_>, limits: &Limits) -> Result<Option<(u64, u64)>, ReadError> {
    use ma_bmff::ByteSource as _;
    let len = bytes.len();
    let mut at = 0u64;
    let mut seen = 0u32;
    while at.saturating_add(8) <= len && seen < limits.max_boxes {
        bytes.fetch(at, 16)?;
        let Some(h) = ma_bmff::read_header(&*bytes, at, len)? else {
            break;
        };
        if h.size < u64::from(h.header_len) {
            break;
        }
        let size = h.size.min(len - at);
        if &h.kind == b"moov" {
            return Ok(Some((at, size)));
        }
        at = at.saturating_add(size);
        seen += 1;
    }
    Ok(None)
}

/// Piste vidéo prise en charge : codec (celui de la 1re entrée prise en charge) et entrées
/// (une entrée d'un autre codec n'est pas utilisable) ; `Err(format)` pour une vidéo d'un autre
/// codec.
pub(super) fn video_conf(track: &Track) -> Result<TrackConf, [u8; 4]> {
    let parsed: Vec<(Option<Codec>, EntryConf)> = track
        .entries
        .iter()
        .map(|e| {
            let (c, length_size, params) = match &e.config {
                CodecConfig::Avc(a) => {
                    let mut params = a.sps.clone();
                    params.extend(a.sps_ext.iter().cloned());
                    params.extend(a.pps.iter().cloned());
                    (Some(Codec::H264), a.length_size, params)
                }
                CodecConfig::Hevc(h) => {
                    let mut params = Vec::new();
                    for t in [32u8, 33, 34] {
                        for (_, units) in h.arrays.iter().filter(|(k, _)| *k == t) {
                            params.extend(units.iter().cloned());
                        }
                    }
                    (Some(Codec::Hevc), h.length_size, params)
                }
                CodecConfig::Mpeg2Video => (Some(Codec::Mpeg2), 0, Vec::new()),
                _ => (None, 0, Vec::new()),
            };
            let conf = EntryConf {
                // Sans codec lu : inutilisable, son codec n'est jamais consulté.
                codec: c.unwrap_or(Codec::H264),
                timescale: track.timescale,
                length_size,
                params,
                config_offset: e.config_offset.unwrap_or(e.offset),
                encrypted: e.protection.is_some(),
                usable: false,
                hdr: container_hdr(e),
            };
            (c, conf)
        })
        .collect();
    let codec = parsed
        .iter()
        .find_map(|(c, _)| *c)
        .ok_or_else(|| track.entries.first().map_or([0; 4], |e| e.original))?;
    let entries = parsed
        .into_iter()
        .map(|(c, mut e)| {
            e.usable = c == Some(codec);
            e
        })
        .collect();
    Ok(TrackConf {
        track_id: track.track_id,
        codec,
        timescale: track.timescale,
        entries,
    })
}

/// Métadonnées HDR et Dolby Vision que déclare l'entrée `e` ; SEI : préfixes (type 39) du `hvcC`.
fn container_hdr(e: &ma_bmff::SampleEntry) -> ContainerHdr {
    let sei = match &e.config {
        CodecConfig::Hevc(h) => h
            .arrays
            .iter()
            .filter(|(k, _)| *k == 39)
            .flat_map(|(_, units)| units.iter().cloned())
            .collect(),
        _ => Vec::new(),
    };
    ContainerHdr {
        dovi: e.dovi,
        mastering: e.mastering,
        content_light: e.content_light,
        sei,
    }
}

/// Échantillons poussés au découpeur, vus du contrôleur déclaré/mesuré : en attente, images
/// déjà résolues, dernier poussé.
struct PushedAt<'a> {
    starts: &'a VecDeque<Pushed>,
    resolved: u32,
    last: ParamAt,
}

impl PushedAt<'_> {
    fn of(starts: &VecDeque<Pushed>, resolved: u32, last: ParamAt) -> PushedAt<'_> {
        PushedAt {
            starts,
            resolved,
            last,
        }
    }

    /// Échantillon dont la tête contient l'octet converti `conv` : le dernier en attente qui
    /// commence avant lui (le jeu d'une AU n'est rendu qu'à la fin de l'AU, pendant la poussée
    /// de l'échantillon suivant) ; le dernier poussé s'il n'y en a pas.
    fn at(&self, conv: u64) -> ParamAt {
        match self.starts.iter().rposition(|p| p.conv <= conv) {
            Some(k) => ParamAt {
                track: self.last.track,
                entry: self.starts[k].entry,
                period: self.starts[k].sample.period,
                sample: self.starts[k].sample.sample,
                decode_idx: self
                    .resolved
                    .saturating_add(u32::try_from(k).unwrap_or(u32::MAX)),
            },
            None => self.last,
        }
    }
}

/// Vide la file du découpeur : fautes et jeux situés dans le fichier (`spans`) ; chaque jeu est
/// aussi vu par le contrôleur déclaré/mesuré (`decl` : contrôleur, échantillons poussés).
fn take_events(
    framer: &mut dyn AuFramer,
    events: &mut SyntaxEvents,
    spans: &VecDeque<Span>,
    buf: &mut Vec<EsEvent>,
    (decl, pushed): (&mut DeclaredChecker, &PushedAt<'_>),
) {
    framer.events(buf);
    for ev in buf.drain(..) {
        match ev {
            EsEvent::Fault(f) => {
                let at = BytePos {
                    offset: file_offset(spans, f.es_offset + u64::from(f.stream_byte)),
                    packet: None,
                };
                events.push_fault(f, Some(at));
            }
            EsEvent::ParamSet(e) => {
                let (offset, inserted) = span_at(spans, e.es_offset);
                decl.param_set(
                    &pushed.at(e.es_offset),
                    &ParamSeen {
                        kind: e.kind,
                        id: e.id,
                        bytes: &e.bytes,
                        inserted,
                    },
                );
                events.push_set(e, offset);
            }
        }
    }
}

/// Offset du fichier de l'octet converti `conv` : dans un morceau, son octet (jeu inséré :
/// offset de la boîte de configuration) ; sur un code de début, le morceau qui le suit.
fn file_offset(spans: &VecDeque<Span>, conv: u64) -> u64 {
    span_at(spans, conv).0
}

/// [`file_offset`], et si l'octet est dans un jeu inséré depuis l'entrée d'échantillon.
fn span_at(spans: &VecDeque<Span>, conv: u64) -> (u64, bool) {
    let k = spans.partition_point(|s| s.conv + s.len <= conv);
    match spans.get(k) {
        Some(s) if s.inserted => (s.file, true),
        Some(s) => (s.file + conv.saturating_sub(s.conv), false),
        None => (spans.back().map_or(0, |s| s.file + s.len), false),
    }
}

/// Lecture anticipée des échantillons d'une piste : au plus `cap` échantillons ([`AHEAD`] pour
/// une vidéo, part de [`OTHERS_AHEAD`] pour une autre piste, voir [`others_ahead`]), avec leur
/// PTS et leur période, et le plus petit de ces PTS (file monotone). Sert aussi aux pistes non
/// vidéo ([`super::tracks::Follower`]).
///
/// Échantillons des tables du `moov` d'abord, puis ceux des fragments, versés par la passe
/// ([`Self::push_fragment`]) dans une file d'attente tant que la fenêtre est pleine. Tant que
/// d'autres fragments peuvent venir (`open`), le dernier échantillon connu n'est pas rendu
/// traitable ([`Self::processable`]) : son PTS suivant est encore inconnu.
/// Échantillons d'un `traf` en file : eux, période, numéro du fragment, taille du tampon, ligne
/// de temps de l'init en vigueur.
type Queued = (std::vec::IntoIter<Sample>, u32, u32, usize, Timeline);

pub(super) struct Ahead<'t> {
    /// Tables du `moov` ; `None` une fois épuisées.
    iter: Option<ma_bmff::SampleIter<'t>>,
    /// Échantillons des fragments pas encore dans la fenêtre (déplacés, jamais copiés) : par
    /// `traf`, avec la période, le numéro du fragment, la taille du tampon et la ligne de temps
    /// de l'init en vigueur à sa lecture ; `queued` en compte le reste.
    queue: VecDeque<Queued>,
    queued: usize,
    /// D'autres fragments peuvent encore en verser.
    open: bool,
    pub(super) samples: VecDeque<Sample>,
    pub(super) pts: VecDeque<i64>,
    periods: VecDeque<u32>,
    /// `(rang, PTS)` croissants : minimum glissant.
    mins: VecDeque<(u64, i64)>,
    /// Rang (ordre de décodage) du 1er échantillon de `samples`.
    pub(super) first: u64,
    /// Fin de la piste atteinte : échantillon hors du fichier (rang, à partir de 0), ou fin des
    /// tables (et des fragments).
    pub(super) beyond: Option<u64>,
    /// L'échantillon hors du fichier vient des tables du `moov` : `check_movie` l'a déjà
    /// constaté (`mp4-sample-out-of-file`), le lecteur ne le redit pas.
    pub(super) beyond_in_tables: bool,
    pub(super) ended: bool,
    /// Échantillons versés par les fragments.
    pub(super) pushed: u64,
    /// Échantillons tirés des tables du `moov` (ils précèdent tous ceux des fragments).
    pub(super) tables_taken: u64,
    /// Échantillons de la fenêtre au plus.
    pub(super) cap: usize,
    /// Dernier échantillon de fragment reçu : fin de son temps de décodage, sa durée, sa période, sa
    /// ligne de temps.
    prev: Option<(u64, u32, u32, Timeline)>,
    /// Rangs des échantillons devant lesquels il en manque ([`BmffSample::AFTER_GAP`]), pas encore
    /// rendus.
    pub(super) gaps: VecDeque<u64>,
}

impl<'t> Ahead<'t> {
    pub(super) fn new(tables: &'t SampleTables) -> Ahead<'t> {
        Ahead {
            iter: Some(tables.iter()),
            queue: VecDeque::new(),
            queued: 0,
            open: false,
            samples: VecDeque::new(),
            pts: VecDeque::new(),
            periods: VecDeque::new(),
            mins: VecDeque::new(),
            first: 0,
            beyond: None,
            beyond_in_tables: false,
            ended: false,
            pushed: 0,
            tables_taken: 0,
            cap: AHEAD,
            prev: None,
            gaps: VecDeque::new(),
        }
    }

    /// Fenêtre de `cap` échantillons au plus (au moins 1).
    pub(super) fn with_cap(mut self, cap: usize) -> Ahead<'t> {
        self.cap = cap.clamp(1, AHEAD);
        self
    }

    /// Rend la mémoire inutile : tampon d'un `traf` presque vidé recopié à sa taille (le dernier
    /// échantillon retenu ne garde pas tout le fragment), fenêtre d'une piste finie lâchée.
    pub(super) fn trim(&mut self) {
        for (it, _, _, size, _) in &mut self.queue {
            if it.len() * 4 < *size {
                *it = it.as_slice().to_vec().into_iter();
                *size = it.len();
            }
        }
        if self.ended && self.samples.is_empty() {
            self.samples = VecDeque::new();
            self.pts = VecDeque::new();
            self.periods = VecDeque::new();
            self.mins = VecDeque::new();
            self.queue = VecDeque::new();
        }
    }

    /// Lecture d'un fichier fragmenté : des échantillons viendront des fragments.
    pub(super) fn open(mut self) -> Ahead<'t> {
        self.open = true;
        self
    }

    /// Plus aucun fragment à venir.
    pub(super) fn close(&mut self) {
        self.open = false;
    }

    /// Verse les échantillons d'un fragment, de période `period` (ignorés une fois la piste
    /// arrêtée) ; `chunk` : numéro du fragment (à partir de 1) ; `timeline` : ligne de temps de
    /// la piste dans l'init en vigueur (un nouvel init peut la changer).
    pub(super) fn push_fragment(
        &mut self,
        samples: Vec<Sample>,
        period: u32,
        chunk: u32,
        timeline: Timeline,
    ) {
        if self.ended || samples.is_empty() {
            return;
        }
        self.pushed += samples.len() as u64;
        self.queued += samples.len();
        let size = samples.len();
        self.queue
            .push_back((samples.into_iter(), period, chunk, size, timeline));
    }

    /// Échantillon suivant de la file : lui (numéro de fragment en morceau), sa période, sa ligne
    /// de temps.
    fn pop_queued(&mut self) -> Option<(Sample, u32, Timeline)> {
        while let Some((it, period, chunk, _, tl)) = self.queue.front_mut() {
            if let Some(s) = it.next() {
                self.queued -= 1;
                return Some((Sample { chunk: *chunk, ..s }, *period, *tl));
            }
            self.queue.pop_front();
        }
        None
    }

    /// Échantillons reçus et pas encore rendus (fenêtre et file).
    pub(super) fn backlog(&self) -> usize {
        self.samples.len() + self.queued
    }

    /// Complète la fenêtre ; un échantillon qui dépasse `len` arrête la piste. `timeline` : celle
    /// des tables du `moov` (un échantillon de fragment a la sienne).
    pub(super) fn fill(&mut self, timeline: &Timeline, len: u64) {
        while !self.ended && self.samples.len() < self.cap {
            let next = if let Some(s) = self.iter.as_mut().and_then(Iterator::next) {
                self.tables_taken += 1;
                Some((s, 0, *timeline))
            } else {
                self.iter = None;
                self.pop_queued()
            };
            let Some((s, period, timeline)) = next else {
                self.ended = !self.open;
                break;
            };
            let rank = self.first + self.samples.len() as u64;
            if s.offset.saturating_add(u64::from(s.size)) > len {
                self.beyond = Some(rank);
                self.beyond_in_tables = self.iter.is_some();
                self.ended = true;
                self.queue.clear();
                self.queued = 0;
                break;
            }
            if self.iter.is_none() && self.gap_before(&s, period, timeline) {
                self.gaps.push_back(rank);
            }
            let pts = timeline.common(s.dts, s.cts_offset);
            while self.mins.back().is_some_and(|&(_, p)| p >= pts) {
                self.mins.pop_back();
            }
            self.mins.push_back((rank, pts));
            self.samples.push_back(s);
            self.pts.push_back(pts);
            self.periods.push_back(period);
        }
    }

    /// Des échantillons manquent devant `s`, de la même période que le précédent : son temps de
    /// décodage dépasse la fin de celui-ci de plus d'une demi-durée (un `tfdt` arrondi s'en écarte
    /// de quelques tics).
    fn gap_before(&mut self, s: &Sample, period: u32, timeline: Timeline) -> bool {
        let end = s.dts.saturating_add(u64::from(s.duration));
        let old = self.prev.replace((end, s.duration, period, timeline));
        old.is_some_and(|(due, duration, p, t)| {
            let late = s.dts.saturating_sub(due);
            p == period && t == timeline && late > 0 && late > u64::from(duration / 2)
        })
    }

    /// Échantillons de la fenêtre traitables maintenant : tous, sauf le dernier connu tant que
    /// d'autres fragments peuvent suivre (rien d'autre n'est connu après lui).
    pub(super) fn processable(&self) -> usize {
        if self.ended || self.iter.is_some() || self.queued > 0 {
            self.samples.len()
        } else {
            self.samples.len().saturating_sub(1)
        }
    }

    /// Retire le 1er échantillon : lui, son PTS, sa période.
    pub(super) fn pop(&mut self) -> Option<(Sample, i64, u32)> {
        let s = self.samples.pop_front()?;
        let p = self.pts.pop_front()?;
        let period = self.periods.pop_front().unwrap_or(0);
        if self.mins.front().is_some_and(|&(r, _)| r == self.first) {
            self.mins.pop_front();
        }
        if self.gaps.front() == Some(&self.first) {
            self.gaps.pop_front();
        }
        self.first += 1;
        Some((s, p, period))
    }

    /// Plus petit PTS des échantillons de la fenêtre.
    pub(super) fn min(&self) -> Option<i64> {
        self.mins.front().map(|&(_, p)| p)
    }
}

/// Échantillon dont la tête est lue : lui, son PTS, sa période, plus petit PTS des suivants
/// connus, début de la fenêtre lue.
#[derive(Clone, Copy)]
struct HeadAt<'s> {
    s: &'s Sample,
    pts: i64,
    period: u32,
    ahead_min: Option<i64>,
    base: u64,
    after_gap: bool,
}

/// Piste vidéo en cours d'indexation : état, découpeur, lecture anticipée, repère.
struct VideoRun<'t> {
    tp: TrackPass,
    framer: Box<dyn AuFramer>,
    ahead: Ahead<'t>,
    timeline: Timeline,
    /// Échantillons annoncés par les tables du `moov`, et listés.
    announced: u64,
    tables_total: u64,
    /// Depuis un nouvel init : entrée de la piste de chaque `sample_description_index` de cet
    /// init (rang − 1 ⇒ entrée, 0 : aucune) ; `None` : celles du `moov` du film, telles quelles.
    entry_map: Option<Vec<u32>>,
    /// Codec de l'init en vigueur (celui des échantillons traités, `TrackPass::codec`, le suit).
    codec: Codec,
    /// Absente d'un nouvel init, d'un codec non lu, ou chiffrée par lui : ses `traf` ne sont plus
    /// indexés.
    detached: bool,
    /// En clair, détachée parce que le dernier init lu la chiffre (dit une fois).
    encrypted_init: bool,
}

/// Échantillon poussé au découpeur, en attente de son AU.
struct Pushed {
    /// Début de sa tête dans le flux converti.
    conv: u64,
    sample: BmffSample,
    pts: i64,
    /// Plus petit PTS des échantillons qui le suivent dans la fenêtre.
    ahead_min: Option<i64>,
    params: bool,
    /// Entrée d'échantillon (rang dans la piste indexée).
    entry: u32,
}

/// État de la piste vidéo en cours d'indexation.
struct TrackPass {
    /// Configuration de la piste (entrées ajoutées par un nouvel init, voir `new_init`).
    conf: Arc<TrackConf>,
    /// Codec du découpeur, des événements et du constructeur d'entrées.
    codec: Codec,
    builder: EntryBuilder,
    events: SyntaxEvents,
    /// Échantillons poussés non encore résolus, dans l'ordre.
    starts: VecDeque<Pushed>,
    spans: VecDeque<Span>,
    /// Octets convertis poussés.
    conv: u64,
    first_done: bool,
    last_publish: Instant,
    /// Entrée dont les jeux ont été donnés au découpeur en dernier ; jeux lus dans le flux
    /// depuis.
    given: Option<u32>,
    inband: bool,
    /// Lignes et octets de jeux envoyés ; plafond atteint.
    param_rows: u64,
    param_bytes: u64,
    params_capped: bool,
    /// Constats déjà émis (une fois par piste).
    reported: Reported,
    /// Plus grand PTS des échantillons lus ; publication suivie par les pistes non vidéo.
    max_pts: i64,
    followed_at: Instant,
    /// fMP4 : plus courte lecture anticipée vue (échantillons connus après un échantillon
    /// traité), fenêtre dite par `mp4-presentation-order`.
    lookahead: usize,
    /// Échantillons résolus pour le contrôleur déclaré/mesuré, vidés par `Pass::drain` une fois
    /// leur image publiée.
    decl_seen: Vec<DeclSeen>,
    /// Échantillons tirés des tables du `moov` (rangs suivants : fragments).
    tables_end: u64,
    /// Dernier échantillon poussé au découpeur (jeux de paramètres vus par le contrôleur
    /// déclaré/mesuré).
    param_at: ParamAt,
}

/// Constats d'une piste déjà émis.
#[derive(Default)]
struct Reported {
    entry: bool,
    units: bool,
    reorder: bool,
}

impl TrackPass {
    /// Dernier échantillon poussé (`sample`, entrée `entry`) vu du contrôleur déclaré/mesuré :
    /// rang de décodage du dernier en attente.
    fn pushed_at(&self, entry: u32, sample: &BmffSample) -> ParamAt {
        ParamAt {
            track: self.conf.track_id,
            entry,
            period: sample.period,
            sample: sample.sample,
            decode_idx: self.builder.resolved().saturating_add(
                u32::try_from(self.starts.len().saturating_sub(1)).unwrap_or(u32::MAX),
            ),
        }
    }

    /// Détail de l'échantillon `s`, de rang `k`, de période `period` (drapeaux des tables) ;
    /// `after_gap` : il en manque devant lui.
    fn sample(&self, k: u64, s: &Sample, period: u32, after_gap: bool) -> BmffSample {
        let encrypted = self.conf.entry(s.entry).is_some_and(|e| e.encrypted);
        // Entrée inutilisable ou au-delà de 16 bits : 0 (aucune entrée, AU refusée).
        let entry = if self.conf.entry(s.entry).is_some() && s.entry <= 0xFFFF {
            s.entry
        } else {
            0
        };
        BmffSample {
            offset: s.offset,
            size: s.size,
            sample: u32::try_from(k + 1).unwrap_or(u32::MAX),
            dts_raw: i64::try_from(s.dts).unwrap_or(i64::MAX),
            cts_offset: s.cts_offset,
            period,
            chunk_or_fragment: s.chunk,
            flags: u32::from(s.sync)
                | if encrypted { BmffSample::ENCRYPTED } else { 0 }
                | if after_gap { BmffSample::AFTER_GAP } else { 0 }
                | (entry << 16),
            display_fields: 0,
        }
    }

    /// Codec de l'entrée `entry`, si ce n'est pas le codec en cours.
    fn other_codec(&self, entry: u32) -> Option<Codec> {
        let codec = self.conf.entry(entry)?.codec;
        (codec != self.codec).then_some(codec)
    }

    /// Rang (ordre de décodage) du prochain échantillon de la piste.
    fn next_rank(&self) -> u64 {
        u64::from(self.builder.resolved()) + self.starts.len() as u64
    }

    /// Résout le 1er échantillon poussé, de métadonnées `au`.
    fn resolve_next(&mut self, au: Option<&AuBoundary>) {
        let Some(p) = self.starts.pop_front() else {
            return;
        };
        let d = self.builder.resolved();
        self.decl_seen.push(DeclSeen {
            sample: p.sample,
            rap: au.map(|a| a.meta.rap),
            picture: au.map_or(PictureType::P, |a| a.meta.picture),
            decode_idx: d,
            nal_type: au.map_or(0, |a| a.meta.first_vcl_type),
            in_fragment: u64::from(p.sample.sample) > self.tables_end,
            pic_struct: au.and_then(|a| a.meta.pic_struct),
        });
        self.builder
            .resolve(p.sample, p.pts, au.map(|a| &a.meta), p.params, p.ahead_min);
        if let Some(a) = au {
            self.events.attach(a.end, d, None);
        }
    }

    /// AU rendues par le découpeur, rapportées à l'échantillon où elles commencent.
    fn add_aus(&mut self, aus: &mut Vec<AuBoundary>) {
        for au in aus.drain(..) {
            // Échantillon de début : le dernier dont la tête commence au plus 3 octets après
            // l'AU (code de début de 4 octets, dont un octet nul compté avec le précédent).
            let at = au.start.saturating_add(3);
            let Some(k) = self.starts.iter().rposition(|p| p.conv <= at) else {
                // AU commencée dans un échantillon déjà résolu (2e AU d'un échantillon).
                continue;
            };
            for _ in 0..k {
                self.resolve_next(None);
            }
            self.resolve_next(Some(&au));
        }
    }

    /// Garde au plus [`MAX_SPANS`] morceaux, et ceux des échantillons non résolus.
    fn trim_spans(&mut self) {
        let keep_from = self
            .starts
            .front()
            .map_or(self.conv, |p| p.conv)
            .saturating_sub(1 << 20);
        while self.spans.len() > MAX_SPANS
            || self
                .spans
                .front()
                .is_some_and(|s| s.conv + s.len < keep_from)
        {
            self.spans.pop_front();
        }
    }
}

/// Contexte de la passe.
struct Pass<'a> {
    src: &'a Source,
    index: &'a BmffIndex,
    cancel: &'a AtomicBool,
    syntax: SyntaxLevel,
    sinks: Sinks,
    limits: Limits,
    /// Échantillons vidéo à traiter (borne des tables), et traités (avancement).
    total: u64,
    done: u64,
    /// fMP4 : fin du dernier fragment lu (avancement en octets).
    frag_done: Option<u64>,
    /// Discontinuités déclarées (source segmentée ; vide pour un fichier) : périodes.
    disc: Arc<Discontinuities>,
    /// Table des segments d'une variante (lecture segment par segment, segments perdus).
    table: Option<Arc<SegmentTable>>,
    /// Offset du `moov` du film (un autre `moov` est un nouvel init).
    first_moov: Option<u64>,
    /// Liste des fragments publiée.
    fragments: Arc<FragmentList>,
    /// Forme fragmentée reconnue à l'ouverture (arbre du film lu jusqu'au `moov`), puis film
    /// fragmenté lu (`mvex`).
    fragmented: bool,
    /// `track_ID` des pistes déclarées dans le `moov` (au plus `Limits::max_tracks`) : seules
    /// pistes d'un message ([`Message::track`], clé de sourdine) ; un `track_ID` lu dans un
    /// fragment et inconnu du film n'en est pas une.
    declared: HashSet<u32>,
    /// Événements MP4 (`emsg`, `emib`, [`super::events`]) et date de leur dernière écriture.
    events: Mp4Events,
    events_written: Instant,
    /// Borne de l'espace de travail (`WORK.MAX.01`), contrôlée à chaque point de contrôle.
    guard: Option<WorkspaceGuard>,
    /// Unités des pistes non vidéo écrites (lignes comptées par la borne).
    units_written: u64,
    /// Variante : début de chaque segment qui touche un segment reconstitué (HLS.RECON.06).
    soft: Arc<[u64]>,
    /// Variante I-frame ([`BmffExtras::iframes_only`]) : fin de `mdat` manquante admise.
    iframes_only: bool,
    /// Pistes d'un nouvel init absentes du film, déjà signalées (une fois chacune).
    unknown_tracks: HashSet<u32>,
    /// Depuis un nouvel init : piste du film qui prend chaque `traf` ; `None` : celle du même
    /// `track_ID`.
    routes: Option<Routes>,
    /// Fragment seul vu dans la tête (`BmffKind::Fragment`).
    lone: Option<Lone>,
    /// Passe d'un fragment seul : pistes de ses `tfhd` (au plus `MAX_LONE_TRACKS`).
    lone_tracks: Option<Vec<u32>>,
    /// Forme de la tête à corriger après la lecture du `moov` (fragment seul dont un `moov`
    /// précède le 1er `moof` au-delà de la tête).
    relabel: bool,
    /// Contrôleur déclaré/mesuré (M8c). Jamais `declared` : [`Self::declared`] = pistes du `moov`.
    decl_check: DeclaredChecker,
    /// Representation d'un MPD : `InbandEventStream` déclarés contre `emsg` lus.
    inband: Option<InbandCheck>,
}

/// Borne de l'espace de travail d'un MP4 ou d'une variante fMP4 (`WORK.MAX.01`, comme
/// `IndexGuard` du TS), contrôlée à chaque point de contrôle de la passe ([`Pass::check`] :
/// boucles des fragments, des vidéos, des autres pistes, des événements, passes de clôture) :
/// `Workspace::over_budget` dès la 1re ligne écrite, puis toutes les [`GUARD_ENTRIES`] lignes
/// (images publiées, unités des autres pistes, événements relevés) et au plus tard tous les
/// [`GUARD_BYTES`] octets lus ; vraie, la passe s'arrête comme par une annulation avec
/// `store-workspace-full`, et sa fin est `OpenError::WorkspaceFull`.
pub(crate) struct WorkspaceGuard {
    pub(crate) workspace: Arc<Workspace>,
    /// Borne atteinte : partagé avec le média (fin d'indexation `WorkspaceFull`).
    pub(crate) full: Arc<AtomicBool>,
    next_entries: u64,
    next_bytes: u64,
}

/// Lignes écrites entre deux contrôles de la borne de l'espace de travail.
const GUARD_ENTRIES: u64 = 4_096;
/// Octets lus au plus entre deux contrôles de la borne.
const GUARD_BYTES: u64 = 256 << 20;

impl WorkspaceGuard {
    pub(crate) fn new(workspace: Arc<Workspace>, full: Arc<AtomicBool>) -> WorkspaceGuard {
        WorkspaceGuard {
            workspace,
            full,
            next_entries: 1,
            next_bytes: GUARD_BYTES,
        }
    }
}

impl Pass<'_> {
    fn check(&mut self) -> Result<(), IndexError> {
        if self.index.store().is_discarded() {
            return Err(IndexError::Store(StoreError::Discarded));
        }
        if self.cancel.load(Ordering::Relaxed) {
            return Err(IndexError::Cancelled);
        }
        self.budget()
    }

    /// Avancement en octets : échantillons traités rapportés à la taille du fichier.
    fn bytes_done(&self) -> u64 {
        if let Some(done) = self.frag_done {
            return done.min(self.src.len());
        }
        if self.total == 0 {
            return 0;
        }
        let len = u128::from(self.src.len());
        let done = u128::from(self.done.min(self.total));
        u64::try_from(len * done / u128::from(self.total)).unwrap_or(u64::MAX)
    }

    /// Constat de `ma-bmff` en message ([`to_message`]), pistes sous l'identifiant public que leur
    /// donne la route en vigueur.
    fn named(&self, f: &Finding, segment: Option<u32>, frame: Option<u32>) -> Message {
        let names = TrackNames {
            declared: &self.declared,
            public: self.routes.as_ref().map(|r| &r.public),
        };
        to_message(f, segment, frame, &names)
    }

    /// Verse le constat `f` ([`Self::named`]).
    fn report(&mut self, f: &Finding, segment: Option<u32>, frame: Option<u32>) {
        let m = self.named(f, segment, frame);
        self.warn(m);
    }

    /// Verse les constats `found` du segment `segment`.
    fn report_all<'f>(
        &mut self,
        found: impl IntoIterator<Item = &'f Finding>,
        segment: Option<u32>,
    ) {
        for f in found {
            self.report(f, segment, None);
        }
    }

    /// Constats du fragment `frag`. Playlist I-frame : un `mdat` plus court qu'annoncé est
    /// conforme (RFC 8216 §3.3), il n'est pas signalé.
    fn report_fragment(&mut self, frag: &Fragment, segment: Option<u32>) {
        let iframes = self.iframes_only;
        let omitted = |f: &Finding| {
            f.def.id == MP4_BOX_TRUNCATED.id && f.path.0.last().is_some_and(|b| &b.0 == b"mdat")
        };
        let faults = frag.faults.iter().filter(|f| !(iframes && omitted(f)));
        self.report_all(frag.findings.iter().chain(faults), segment);
    }

    fn warn(&mut self, m: Message) {
        self.sinks.main.push(m);
    }

    /// Constats du contrôleur déclaré/mesuré versés (`complete` : indexation complète, voir
    /// [`DeclaredChecker::finish`]).
    fn finish_declared(&mut self, complete: bool) {
        #[cfg(test)]
        self.index.set_declared_peaks(self.decl_check.peaks());
        for (f, frame) in self.decl_check.finish(complete) {
            let m = to_message(
                &f,
                None,
                frame,
                // Contrôleur nourri d'identifiants publics.
                &TrackNames {
                    declared: &self.declared,
                    public: None,
                },
            );
            self.warn(m);
        }
    }

    /// Variante : `ott-segment-lost` pour chaque segment absent de la table, messages de la table
    /// (`store-cache-full`) ; à la fin de la passe, ou à son arrêt.
    fn report_lost(&mut self) {
        if let Some(t) = &self.table {
            for m in LostSegments::new(Arc::clone(t)).drain() {
                self.sinks.main.push(m);
            }
        }
    }

    /// Cohérence des flux d'événements de la Representation (une fois ; `complete` : la passe est
    /// allée au bout). Une erreur de la base (jetée, écrivain arrêté) n'a rien à signaler de plus.
    fn report_inband(&mut self, complete: bool) {
        if let Some(check) = self.inband.take() {
            let _ = write_coherence(self.index.store(), check.finish(complete));
        }
    }

    /// Verse les messages de syntaxe et envoie les jeux prêts (au plus le plafond de la piste).
    fn drain(&mut self, tp: &mut TrackPass) -> Result<(), StoreError> {
        // Images publiées (ou publiées par l'appelant juste après) seulement : une passe arrêtée
        // ne juge que ce qui a été indexé.
        let published = tp.builder.published();
        let ready = tp.decl_seen.partition_point(|d| d.decode_idx < published);
        for d in tp.decl_seen.drain(..ready) {
            self.decl_check.video_sample(tp.conf.track_id, &d);
        }
        self.decl_check.publish(tp.conf.track_id, published);
        if !tp.events.has_output() {
            return Ok(());
        }
        for m in tp.events.take_messages() {
            match &mut self.sinks.syntax {
                Some((s, _)) => s.push(m),
                None => self.sinks.main.push(m),
            }
        }
        let mut rows = tp.events.take_rows();
        if tp.params_capped {
            return Ok(());
        }
        let mut keep = 0;
        for r in &rows {
            if tp.param_rows >= MAX_PARAM_ROWS
                || tp.param_bytes + r.bytes.len() as u64 > MAX_PARAM_BYTES
            {
                tp.params_capped = true;
                break;
            }
            tp.param_rows += 1;
            tp.param_bytes += r.bytes.len() as u64;
            keep += 1;
        }
        rows.truncate(keep);
        if tp.params_capped {
            let m = Message::new(
                &MP4_PARAM_SETS_LIMIT,
                Severity::Warning,
                Family::Mp4,
                SAMPLES_SUB,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .on_track(tp.conf.track_id)
            .param("limit", Param::UInt(tp.param_rows));
            self.warn(m);
        }
        if rows.is_empty() {
            Ok(())
        } else {
            self.index.store().put_param_sets(rows)
        }
    }

    /// Publie ce qui est publiable (`all` : fin de la piste) si le 1er lot est atteint, la
    /// cadence échue ou l'attente pleine ; points de reprise coupés et ordre de présentation
    /// rompu signalés.
    fn step(&mut self, tp: &mut TrackPass, all: bool) -> Result<(), StoreError> {
        let pending = tp.builder.resolved();
        let due = if tp.first_done {
            tp.last_publish.elapsed() >= PUBLISH_EVERY
        } else {
            // fMP4 : 1re publication dès qu'une image est publiable.
            self.fragmented || pending >= FIRST_BATCH
        };
        if !(all || due || tp.builder.pending() >= MAX_PENDING) {
            self.index.advance(self.bytes_done());
            return Ok(());
        }
        let batch = tp.builder.take(all);
        for (decode_idx, frames) in tp.builder.cut.drain(..) {
            self.sinks.main.push(
                Message::new(
                    &RECOVERY_UNRESOLVED,
                    Severity::Warning,
                    Family::Video,
                    VIDEO_SUB,
                )
                .param("frames", Param::UInt(u64::from(frames)))
                .frame(decode_idx),
            );
        }
        if let Some(d) = tp.builder.reorder
            && !tp.reported.reorder
        {
            tp.reported.reorder = true;
            let m = Message::new(
                &MP4_PRESENTATION_ORDER,
                Severity::Warning,
                Family::Mp4,
                SAMPLES_SUB,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .on_track(tp.conf.track_id)
            // Fenêtre réelle : en fMP4, la plus courte lecture anticipée vue.
            .param("window", Param::UInt(tp.lookahead as u64))
            .frame(d);
            self.warn(m);
        }
        self.drain(tp)?;
        if batch.is_some() {
            tp.first_done = true;
            tp.last_publish = Instant::now();
        }
        let done = self.bytes_done();
        self.sinks.progress(done);
        self.index.publish(tp.conf.track_id, batch, done)
    }

    /// Message une fois par piste pour une entrée d'échantillon inutilisable.
    fn bad_entry(&mut self, tp: &mut TrackPass, k: u64, entry: u32) {
        if tp.reported.entry {
            return;
        }
        tp.reported.entry = true;
        let m = Message::new(
            &MP4_SAMPLE_ENTRY_INVALID,
            Severity::Warning,
            Family::Mp4,
            SAMPLES_SUB,
        )
        .param("track", Param::UInt(u64::from(tp.conf.track_id)))
        .on_track(tp.conf.track_id)
        .param("sample", Param::UInt(k + 1))
        .param("entry", Param::UInt(u64::from(entry)));
        self.warn(m);
    }

    /// Piste vidéo `conf` de tables `tables` et de repère `timeline`, prête à l'indexation ;
    /// `fragmented` : ses échantillons viendront aussi des fragments.
    fn video_run<'t>(
        &self,
        conf: &Arc<TrackConf>,
        tables: &'t SampleTables,
        timeline: Timeline,
        fragmented: bool,
    ) -> VideoRun<'t> {
        let now = Instant::now();
        let ahead = Ahead::new(tables);
        VideoRun {
            tp: TrackPass {
                conf: Arc::clone(conf),
                codec: conf.codec,
                builder: EntryBuilder::new(conf.codec),
                events: SyntaxEvents::new(conf.codec, conf.track_id, None),
                starts: VecDeque::new(),
                spans: VecDeque::new(),
                conv: 0,
                first_done: false,
                last_publish: now,
                given: None,
                inband: false,
                param_rows: 0,
                param_bytes: 0,
                params_capped: false,
                reported: Reported::default(),
                max_pts: i64::MIN,
                followed_at: now,
                lookahead: AHEAD,
                decl_seen: Vec::new(),
                tables_end: 0,
                param_at: ParamAt {
                    track: conf.track_id,
                    ..ParamAt::default()
                },
            },
            framer: ma_es::framer_with(
                conf.codec,
                FramerOptions {
                    syntax: self.syntax,
                },
            ),
            ahead: if fragmented { ahead.open() } else { ahead },
            timeline,
            announced: tables.announced,
            tables_total: tables.bound(),
            entry_map: None,
            codec: conf.codec,
            detached: false,
            encrypted_init: false,
        }
    }

    /// Indexe la piste vidéo `conf` de tables `tables` (voir le module) ; les pistes non vidéo
    /// `followers` suivent ses publications.
    fn track(
        &mut self,
        conf: &Arc<TrackConf>,
        tables: &SampleTables,
        timeline: Timeline,
        head: &BmffBytes<'_>,
        followers: &mut [Follower<'_>],
    ) -> Result<(), IndexError> {
        let mut vr = self.video_run(conf, tables, timeline, false);
        self.pump(&mut vr, head, followers)?;
        self.finish_video(&mut vr)
    }

    /// Traite les échantillons traitables de `vr` ([`Ahead::processable`]) : têtes lues par
    /// séries, poussées au découpeur, publications ; les pistes non vidéo `followers` suivent.
    fn pump(
        &mut self,
        vr: &mut VideoRun<'_>,
        head: &BmffBytes<'_>,
        followers: &mut [Follower<'_>],
    ) -> Result<(), IndexError> {
        let remote = self.src.locality() == Locality::Remote;
        let len = self.src.len();
        let mut window = Vec::new();
        loop {
            self.check()?;
            vr.ahead.fill(&vr.timeline, len);
            let avail = vr.ahead.processable();
            if avail == 0 {
                break;
            }
            let end = run_end(&vr.ahead.samples.make_contiguous()[..avail], 0, remote);
            // Rangs, dans la série, des échantillons devant lesquels il en manque.
            let first = vr.ahead.first;
            let gaps: Vec<u64> = vr
                .ahead
                .gaps
                .iter()
                .map(|r| r - first)
                .take_while(|&j| j < end as u64)
                .collect();
            let run: Vec<(Sample, i64, u32)> = (0..end).filter_map(|_| vr.ahead.pop()).collect();
            vr.tp.tables_end = vr.ahead.tables_taken;
            vr.tp.max_pts = run.iter().fold(vr.tp.max_pts, |m, r| m.max(r.1));
            // Vidéo de référence : couverture des instants, qui situe les événements.
            if self.events.reference() == Some(vr.tp.conf.track_id) {
                for r in &run {
                    self.events.cover(r.2, r.1);
                }
            }
            vr.ahead.fill(&vr.timeline, len);
            let base = run[0].0.offset;
            // Piste chiffrée : tables seules, aucun octet de ses échantillons n'est lu.
            let tables_only = vr.tp.conf.encrypted();
            window.clear();
            if !tables_only {
                let last = &run[run.len() - 1].0;
                let n = usize::try_from(window_end(last).saturating_sub(base)).unwrap_or(0);
                window.resize(n, 0);
                ma_bmff::ByteSource::read_at(head, base, &mut window)
                    .map_err(|e| read_error(head, &e))?;
            }
            // Plus petit PTS après chaque échantillon de la série : suite de la série, puis
            // fenêtre restante.
            let mut after = vec![vr.ahead.min(); run.len()];
            for j in (0..run.len().saturating_sub(1)).rev() {
                let next = run[j + 1].1;
                after[j] = Some(after[j + 1].map_or(next, |m| m.min(next)));
            }
            // Lecture anticipée réelle tant que la suite de la piste n'est pas toute connue (MP4
            // plat : fenêtre pleine jusque-là).
            if !vr.ahead.ended {
                vr.tp.lookahead = vr.tp.lookahead.min(vr.ahead.backlog());
            }
            for (j, ((s, pts, period), ahead_min)) in (0u64..).zip(run.iter().zip(after)) {
                let at = HeadAt {
                    s,
                    pts: *pts,
                    period: *period,
                    ahead_min,
                    base,
                    after_gap: gaps.contains(&j),
                };
                if let Some(codec) = vr.tp.other_codec(s.entry) {
                    self.change_codec(vr, codec)?;
                }
                if tables_only {
                    self.table_sample(&mut vr.tp, &at);
                } else {
                    self.sample_head(&mut vr.tp, vr.framer.as_mut(), &at, &window)?;
                }
                if self.done.is_multiple_of(CHECK_EVERY) {
                    self.check()?;
                    self.drain(&mut vr.tp)?;
                }
            }
            self.drain(&mut vr.tp)?;
            self.step(&mut vr.tp, false)?;
            if vr.tp.last_publish != vr.tp.followed_at {
                vr.tp.followed_at = vr.tp.last_publish;
                self.follow(followers, Some(vr.tp.max_pts.saturating_add(FOLLOW_LEAD)))?;
            }
        }
        Ok(())
    }

    /// Fin de la piste vidéo de `vr` (tout traité) : coupe signalée, AU restantes résolues,
    /// dernière publication.
    fn finish_video(&mut self, vr: &mut VideoRun<'_>) -> Result<(), IndexError> {
        let tp = &mut vr.tp;
        if let Some(rank) = vr.ahead.beyond.filter(|_| !vr.ahead.beyond_in_tables) {
            let m = Message::new(
                &MP4_SAMPLES_BEYOND_FILE,
                Severity::Warning,
                Family::Mp4,
                SAMPLES_SUB,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .on_track(tp.conf.track_id)
            .param("sample", Param::UInt(rank + 1))
            .param("announced", Param::UInt(vr.announced + vr.ahead.pushed));
            self.warn(m);
        }
        self.flush_framer(tp, vr.framer.as_mut())?;
        // Tout est jugé : la file des `traf` de la piste est lâchée.
        self.decl_check.drop_track(tp.conf.track_id);
        Ok(())
    }

    /// Les échantillons suivants de `vr` sont de codec `codec` (nouvel init) : images de l'ancien
    /// résolues et publiées, puis découpeur, événements et constructeur d'entrées repartent ;
    /// rangs et numéros d'ordre des jeux continus.
    fn change_codec(&mut self, vr: &mut VideoRun<'_>, codec: Codec) -> Result<(), IndexError> {
        let tp = &mut vr.tp;
        self.flush_framer(tp, vr.framer.as_mut())?;
        let track = tp.conf.track_id;
        self.index.note_codec(track, tp.builder.resolved(), codec);
        let serial = tp.events.next_serial();
        tp.events = SyntaxEvents::new(codec, track, None);
        tp.events.set_serial_base(serial);
        tp.builder.restart(codec);
        tp.codec = codec;
        tp.conv = 0;
        tp.spans.clear();
        tp.given = None;
        tp.inband = false;
        vr.framer = ma_es::framer_with(
            codec,
            FramerOptions {
                syntax: self.syntax,
            },
        );
        Ok(())
    }

    /// Fin du flux donné au découpeur : AU restantes résolues, tout publié.
    fn flush_framer(
        &mut self,
        tp: &mut TrackPass,
        framer: &mut dyn AuFramer,
    ) -> Result<(), IndexError> {
        let mut aus = Vec::new();
        let mut evs = Vec::new();
        framer.finish(&mut aus);
        let pushed = PushedAt::of(&tp.starts, tp.builder.resolved(), tp.param_at);
        let decl = (&mut self.decl_check, &pushed);
        take_events(framer, &mut tp.events, &tp.spans, &mut evs, decl);
        tp.add_aus(&mut aus);
        let mut resolved = 0usize;
        while !tp.starts.is_empty() {
            tp.resolve_next(None);
            resolved += 1;
            if resolved.is_multiple_of(MAX_PENDING) {
                self.step(tp, false)?;
            }
        }
        let added = tp.builder.resolved();
        tp.events.finish(added);
        tp.events.report_lost(framer.dropped_events());
        self.step(tp, true)?;
        Ok(())
    }

    /// Unités des pistes non vidéo jusqu'à l'instant `limit` (`None` : toutes), par lots, avec
    /// leur segment et leur horizon ; coupe d'une piste à la fin du fichier signalée une fois.
    fn follow(
        &mut self,
        followers: &mut [Follower<'_>],
        limit: Option<i64>,
    ) -> Result<(), IndexError> {
        let flush = backlog_flush(followers);
        for (k, f) in followers.iter_mut().enumerate() {
            if f.reported {
                continue;
            }
            // fMP4 : une piste qui devance trop la vidéo, ou les plus chargées quand la somme des
            // arriérés dépasse la borne, sont vidées sans attendre (mémoire bornée).
            let limit =
                limit.filter(|_| f.ahead.backlog() <= FOLLOW_BACKLOG && !flush.contains(&k));
            loop {
                self.check()?;
                let units = f.take(limit, FOLLOW_BATCH);
                if let Some(ev) = &mut f.events {
                    self.event_samples(f.row.pid, ev, &units)?;
                    self.publish_events(false)?;
                }
                let n = units.len();
                let (segs, horizon) = f.marks();
                if n == 0 && segs.is_empty() && horizon.is_none() {
                    break;
                }
                if let Some((k, false)) = f.went_back {
                    f.went_back = Some((k, true));
                    let m = Message::new(
                        &MP4_TRACK_ORDER,
                        Severity::Warning,
                        Family::Mp4,
                        SAMPLES_SUB,
                    )
                    .param("track", Param::UInt(u64::from(f.row.pid)))
                    .on_track(f.row.pid)
                    .param("sample", Param::UInt(k + 1))
                    .param("window", Param::UInt(f.ahead.cap as u64));
                    self.warn(m);
                }
                // Coupe notée avant l'horizon final : aucune image d'après n'est jamais
                // `Complete` (`super::align`).
                if let Some(end) = f.cut_end()
                    && self.index.cut_of(f.row.pid).is_none()
                {
                    self.index.note_cut(f.row.pid, end);
                }
                self.done += n as u64;
                self.units_written += n as u64;
                self.index.store().put_units_with_segments(
                    units,
                    segs,
                    horizon.map(|h| (f.row.pid, h)).into_iter().collect(),
                )?;
                self.index.advance(self.bytes_done());
                if n < FOLLOW_BATCH {
                    break;
                }
            }
            if f.finished() {
                f.reported = true;
                if let Some(rank) = f.ahead.beyond.filter(|_| !f.ahead.beyond_in_tables) {
                    let m = Message::new(
                        &MP4_SAMPLES_BEYOND_FILE,
                        Severity::Warning,
                        Family::Mp4,
                        SAMPLES_SUB,
                    )
                    .param("track", Param::UInt(u64::from(f.row.pid)))
                    .on_track(f.row.pid)
                    .param("sample", Param::UInt(rank + 1))
                    .param("announced", Param::UInt(f.announced + f.ahead.pushed));
                    self.warn(m);
                }
            }
        }
        self.publish_events(false)
    }

    /// `emib` des échantillons `units` de la piste d'événements `f` (lus un à un, au plus
    /// [`MAX_EVENT_SAMPLE`] octets chacun, [`MAX_EVENT_BYTES`] par fichier ; plus aucun dès
    /// [`MAX_MP4_EVENTS`] atteint) ; échantillon illisible, trop grand ou aux boîtes coupées
    /// signalé une fois par piste. Annulation vérifiée toutes les [`CHECK_EVERY`] unités ou
    /// [`CHECK_EVENT_BYTES`] octets lus ; lot écrit dès qu'il est plein.
    fn event_samples(
        &mut self,
        track: u32,
        f: &mut EventTrack,
        units: &[Unit],
    ) -> Result<(), IndexError> {
        let mut notices = Vec::new();
        let mut buf = Vec::new();
        let mut since = 0u64;
        for (k, u) in (0u64..).zip(units) {
            if self.events.capped() {
                break;
            }
            if k.is_multiple_of(CHECK_EVERY) || since >= CHECK_EVENT_BYTES {
                since = 0;
                self.check()?;
            }
            if self.events.full() {
                self.publish_events(false)?;
            }
            let sample = Param::UInt(u.seq + 1);
            if u.size > MAX_EVENT_SAMPLE {
                if !std::mem::replace(&mut f.large, true) {
                    let m = Message::new(
                        &MP4_EVENT_SAMPLE_TOO_LARGE,
                        Severity::Warning,
                        Family::Mp4,
                        SAMPLES_SUB,
                    )
                    .param("track", Param::UInt(u64::from(track)))
                    .on_track(track)
                    .param("sample", sample)
                    .param("size", Param::UInt(u64::from(u.size)))
                    .param("limit", Param::UInt(u64::from(MAX_EVENT_SAMPLE)))
                    .at(u.offset);
                    self.warn(m);
                }
                continue;
            }
            if !self.events.spend(u64::from(u.size), &mut notices) {
                break;
            }
            since += u64::from(u.size);
            buf.clear();
            buf.resize(u.size as usize, 0);
            read_full(self.src, u.offset, &mut buf).map_err(IndexError::Io)?;
            match parse_event_sample(&buf, &self.limits) {
                Err(_) => {
                    if !std::mem::replace(&mut f.invalid, true) {
                        let m = Message::new(
                            &MP4_EVENT_SAMPLE_INVALID,
                            Severity::Warning,
                            Family::Mp4,
                            SAMPLES_SUB,
                        )
                        .param("track", Param::UInt(u64::from(track)))
                        .on_track(track)
                        .param("sample", sample)
                        .at(u.offset);
                        self.warn(m);
                    }
                }
                Ok(boxes) => {
                    if boxes.truncated && !std::mem::replace(&mut f.boxes, true) {
                        let m = Message::new(
                            &ma_bmff::messages::MP4_COUNT_LIMIT,
                            Severity::Warning,
                            Family::Mp4,
                            SAMPLES_SUB,
                        )
                        .param("kind", Param::Text("event-boxes".to_owned()))
                        .param("limit", Param::UInt(u64::from(self.limits.max_side_boxes)))
                        .on_track(track)
                        .at(u.offset);
                        self.warn(m);
                    }
                    for ev in &boxes.events {
                        if let EventSample::Emib(e) = ev {
                            self.events.emib(u, f.timescale, e, &mut notices);
                        }
                    }
                }
            }
        }
        self.notify(&notices);
        Ok(())
    }

    /// Messages des bornes des événements ([`EventNotice`]).
    fn notify(&mut self, notices: &[EventNotice]) {
        for n in notices {
            let m = match n {
                EventNotice::Capped => Message::new(
                    &MP4_EVENTS_CAPPED,
                    Severity::Warning,
                    Family::Mp4,
                    FRAGMENTS_SUB,
                )
                .param("max", Param::UInt(MAX_MP4_EVENTS)),
                EventNotice::Unsettled => Message::new(
                    &MP4_EVENTS_UNSETTLED,
                    Severity::Warning,
                    Family::Mp4,
                    FRAGMENTS_SUB,
                )
                .param("limit", Param::UInt(MAX_UNSETTLED as u64)),
                EventNotice::BytesCapped => Message::new(
                    &MP4_EVENT_BYTES_CAPPED,
                    Severity::Warning,
                    Family::Mp4,
                    SAMPLES_SUB,
                )
                .param("limit", Param::UInt(MAX_EVENT_BYTES)),
            };
            self.warn(m);
        }
    }

    /// Écrit les événements situés et les unités de la pseudo-piste `EMSG_TRACK` (avec ses
    /// segments, et son horizon final si `last`) : par lots pleins (lignes ou octets), à la
    /// cadence des publications, ou à la fin.
    fn publish_events(&mut self, last: bool) -> Result<(), IndexError> {
        self.events.settle();
        let due = last || self.events.full() || self.events_written.elapsed() >= PUBLISH_EVERY;
        if !due {
            return Ok(());
        }
        let Some(b) = self.events.take(last) else {
            return Ok(());
        };
        self.events_written = Instant::now();
        let store = self.index.store();
        if let Some(t) = b.track {
            store.put_tracks(vec![t])?;
        }
        store.put_units_with_events(
            b.units,
            b.segments,
            b.horizon.into_iter().collect(),
            b.events,
        )?;
        Ok(())
    }

    /// fMP4 : lit les fragments un à un (voir le module) ; verse leurs échantillons aux pistes
    /// vidéo `runs` et aux autres pistes `followers` (repères `timelines`), publie la ligne de
    /// chaque fragment, indexe ce qui est devenu traitable. Les constats de `ma-bmff` (coupes)
    /// vont au flux de messages.
    ///
    /// Variante (table des segments) : chaque segment est lu jusqu'à sa fin (les boîtes qui
    /// suivent son dernier fragment restent les siennes), ses fragments contrôlés à sa frontière
    /// (`Boundary`), ses constats rapportés à lui ; un segment perdu à la lecture est sauté
    /// (`ReadAt::resume_point`, nouvelle période). Un `moov` rencontré devant un fragment (init
    /// d'une variante, ou `moov` en cours de fichier) remplace l'init courant (`new_init`).
    fn read_fragments(
        &mut self,
        (reader, checker): (&mut FragmentReader, &mut FragmentChecker),
        runs: &mut [VideoRun<'_>],
        followers: &mut [Follower<'_>],
        timelines: &mut [Timeline],
        heads: &BmffBytes<'_>,
    ) -> Result<(), IndexError> {
        let src = self.src;
        let len = src.len();
        let mut bytes = BmffBytes::new(src, self.cancel);
        if src.locality() == Locality::Remote {
            bytes = bytes.read_ahead(FRAGMENT_READ_AHEAD);
        }
        let limits = self.limits.clone();
        let table = self.table.clone();
        let mut disc = self.disc.cursor();
        let mut period = 0u32;
        let mut from = 0u64;
        let mut capped = false;
        let mut cur = SegCursor::default();
        let mut seen_styp = false;
        let mut tops = TopRanks::new(table.is_none());
        let mut beyond = BeyondSegment::default();
        loop {
            self.check()?;
            let Some(end) = cur.enter(table.as_deref(), from, len) else {
                break;
            };
            let (seg, seg_first) = (cur.seg, cur.first);
            self.enter_segment(&mut beyond, seg);
            bytes.set_limit(end);
            let at = Boundary {
                segment: seg,
                segment_start: seg_first,
            };
            // Nouvel init devant le fragment.
            match self.moov_ahead(&bytes, from, end) {
                Ok(Some(init)) => self.new_init(
                    init,
                    seg,
                    (&mut *reader, &mut *checker),
                    runs,
                    followers,
                    timelines,
                )?,
                Ok(None) => {}
                Err(e) => {
                    from = self.resume(&bytes, &e, from, table.as_deref())?;
                    continue;
                }
            }
            let next = reader.next(&bytes, from, end, &limits, self.cancel);
            let mut frag = match next {
                Ok(Some(f)) => f,
                Ok(None) => {
                    self.trailing(reader, checker, at, period, cur.start, (runs, timelines));
                    if table.is_some() && end < len {
                        from = end;
                        continue;
                    }
                    break;
                }
                Err(e) => {
                    from = self.resume(&bytes, &e, from, table.as_deref())?;
                    continue;
                }
            };
            self.report_fragment(&frag, seg);
            let frag_end = frag.range.end.min(len);
            // Nouvelle période au 1er fragment dont la plage contient ou suit une discontinuité
            // (une discontinuité avant le 1er fragment n'en ouvre pas : il est en période 0).
            if disc.hit(frag_end.saturating_sub(1)) && frag.index > 0 {
                period += 1;
                // Discontinuité déclarée : suite des `tfdt` et des `mfhd` réamorcée (décision 8).
                checker.declare();
            }
            self.see_fragment(checker, &frag, at);
            let read_ids = self.route_fragment(&mut frag);
            // `emsg` du fragment : v0 rapporté au début de son segment (variante, ou `styp` d'un
            // fichier qui en a : segment CMAF à morceaux), sinon de son fragment.
            let reference = emsg_reference(&frag, runs, followers, timelines);
            let start = reference.and_then(|(id, tl)| fragment_start(&frag, id, &tl));
            seen_styp |= frag.styp.is_some();
            let opens = seg.map_or(!seen_styp || frag.styp.is_some(), |_| seg_first);
            if opens || cur.start.is_none() {
                cur.start = start;
            }
            self.place_emsg(&frag.emsg, period, cur.start, reference.map(|r| r.1));
            // Avant la ligne (rang de la 1re image) et le contrôleur (boîtes des échantillons).
            if table.is_some() {
                beyond.drop_from(&mut frag.trafs, frag.moof_offset, end, &self.declared);
            }
            let mut row = fragment_row(&frag, period, runs, followers, timelines);
            row.tracks = read_ids.unwrap_or(row.tracks);
            tops.rank(&bytes, &frag, frag_end, &mut row, &limits);
            push_trafs(
                std::mem::take(&mut frag.trafs),
                (period, frag.index.saturating_add(1), seg),
                (runs, &mut self.decl_check),
                followers,
            );
            self.publish_fragment(row, frag.moof_offset, &mut capped);
            self.frag_done = Some(frag_end);
            cur.first = false;
            // Variante : un `mdat` annoncé au-delà de son segment ne fait pas sauter le suivant.
            from = if table.is_some() {
                frag.range.end.min(end).max(from.saturating_add(1))
            } else {
                frag.range.end
            };
            self.index_ready(runs, followers, heads)?;
        }
        self.enter_segment(&mut beyond, None);
        self.report_all(&checker.finish(), None);
        Ok(())
    }

    /// La lecture passe au segment `segment` (`None` : fin) : échantillons écartés de celui qu'elle
    /// quitte (`mp4-samples-beyond-segment`), par piste déclarée.
    fn enter_segment(&mut self, beyond: &mut BeyondSegment, segment: Option<u32>) {
        if beyond.segment == segment {
            return;
        }
        let left = std::mem::replace(&mut beyond.segment, segment);
        for (track, (count, moof)) in std::mem::take(&mut beyond.tracks) {
            // Playlist I-frame : ce que le segment omet est conforme (RFC 8216 §3.3).
            if self.iframes_only {
                continue;
            }
            let m = Message::new(
                &MP4_SAMPLES_BEYOND_SEGMENT,
                Severity::Warning,
                Family::Mp4,
                SAMPLES_SUB,
            )
            .param("track", Param::UInt(u64::from(track)))
            .on_track(track)
            .param("count", Param::UInt(count))
            .at(moof);
            self.warn(with_segment(m, left));
        }
    }

    /// `track_ID` du fragment `frag` relevés tels que lus (fragment seul, structure), puis, depuis
    /// un nouvel init, ses `traf` mis sous l'identifiant public de la piste qui les prend
    /// ([`Routes::apply`]) : la suite ne connaît que lui. Rend alors les `track_ID` lus.
    fn route_fragment(&mut self, frag: &mut Fragment) -> Option<Vec<u32>> {
        self.note_lone_tracks(frag);
        self.index
            .structure
            .add_fragment(frag, self.limits.max_tracks);
        let routes = self.routes.as_ref()?;
        let ids = frag.trafs.iter().map(|t| t.track_id).collect();
        routes.apply(frag);
        Some(ids)
    }

    /// Fragment seul : pistes des `traf` de `frag` retenues (ordre d'apparition, au plus
    /// [`MAX_LONE_TRACKS`]).
    fn note_lone_tracks(&mut self, frag: &Fragment) {
        let Some(tracks) = &mut self.lone_tracks else {
            return;
        };
        for t in &frag.trafs {
            if !tracks.contains(&t.track_id) && tracks.len() < MAX_LONE_TRACKS {
                tracks.push(t.track_id);
            }
        }
    }

    /// Contrôles de suite du fragment `frag` (frontière `at`). 1er fragment d'un segment qui
    /// touche un segment reconstitué (HLS.RECON.06) : une rupture de continuité y est un
    /// avertissement marqué `reconstructed`.
    fn see_fragment(&mut self, checker: &mut FragmentChecker, frag: &Fragment, at: Boundary) {
        let soft = at.segment_start
            && self
                .table
                .as_deref()
                .zip(at.segment)
                .is_some_and(|(t, i)| self.soft.binary_search(&t.fixed(i).virt.start).is_ok());
        for f in &checker.see(frag, at) {
            let m = self.named(f, None, None);
            self.warn(if soft && is_continuity(f) {
                m.at_soft_boundary()
            } else {
                m
            });
        }
        // Durées et instants de composition de ses échantillons (fMP4 local seulement).
        if self.table.is_some() {
            self.decl_check.variant();
        }
        self.decl_check.fragment(frag);
    }

    /// Ligne du fragment publiée ; au-delà du plafond de la liste, `mp4-too-many-fragments`
    /// (une fois, `capped`).
    fn publish_fragment(&mut self, row: FragmentRow, moof_offset: u64, capped: &mut bool) {
        if self.fragments.push(row) || *capped {
            return;
        }
        *capped = true;
        let m = Message::new(
            &MP4_TOO_MANY_FRAGMENTS,
            Severity::Warning,
            Family::Mp4,
            FRAGMENTS_SUB,
        )
        .param("limit", Param::UInt(u64::from(self.fragments.cap())))
        .at(moof_offset);
        self.warn(m);
    }

    /// Indexe ce qui est devenu traitable après un fragment : vidéos, puis autres pistes jusqu'à
    /// la vidéo la plus avancée (toutes sans vidéo).
    fn index_ready(
        &mut self,
        runs: &mut [VideoRun<'_>],
        followers: &mut [Follower<'_>],
        heads: &BmffBytes<'_>,
    ) -> Result<(), IndexError> {
        for vr in runs.iter_mut() {
            self.pump(vr, heads, followers)?;
        }
        let limit = runs
            .iter()
            .map(|r| r.tp.max_pts)
            .max()
            .map(|m| m.saturating_add(FOLLOW_LEAD));
        self.follow(followers, limit)?;
        self.index.advance(self.bytes_done());
        self.check()
    }

    /// Borne de l'espace de travail ([`WorkspaceGuard`]) : `Cancelled` quand elle est atteinte
    /// (message `store-workspace-full` émis).
    fn budget(&mut self) -> Result<(), IndexError> {
        let Some(g) = &self.guard else {
            return Ok(());
        };
        let done = self.bytes_done();
        // Lignes écrites : images publiées (index en mémoire), unités des autres pistes,
        // événements relevés.
        let frames: u64 = self
            .index
            .videos()
            .iter()
            .map(|&(id, _)| u64::from(self.index.published(id)))
            .sum();
        let rows = frames + self.units_written + self.events.admitted();
        if rows < g.next_entries && done < g.next_bytes {
            return Ok(());
        }
        let Some(g) = &mut self.guard else {
            return Ok(());
        };
        g.next_entries = rows.max(1) + GUARD_ENTRIES;
        g.next_bytes = done.saturating_add(GUARD_BYTES);
        if !g.workspace.over_budget() {
            return Ok(());
        }
        g.full.store(true, Ordering::Relaxed);
        let max = g.workspace.max_bytes().unwrap_or(0) >> 20;
        let m = Message::new(&ma_store::WORKSPACE_FULL, Severity::Error, Family::File, "")
            .param("max", Param::UInt(max));
        self.warn(m);
        // Plus de contrôle : la passe s'arrête.
        self.guard = None;
        Err(IndexError::Cancelled)
    }

    /// Boîtes lues après le dernier fragment (de la ressource, ou du segment de variante `at`) :
    /// constats, `emsg` (v0 rapporté au début du segment `seg_start` s'il est connu, v1 à la ligne
    /// de temps du film), contrôles.
    fn trailing(
        &mut self,
        reader: &mut FragmentReader,
        checker: &mut FragmentChecker,
        at: Boundary,
        period: u32,
        seg_start: Option<i64>,
        (runs, timelines): (&[VideoRun<'_>], &[Timeline]),
    ) {
        let Some(t) = reader.take_trailing() else {
            return;
        };
        for f in &t.findings {
            self.report(f, at.segment, None);
        }
        // `emsg` après le dernier fragment : v0 seulement par le début de son segment.
        let v0 = seg_start.filter(|_| at.segment.is_some());
        self.place_emsg(&t.emsg, period, v0, film_timeline(runs, timelines));
        for f in &checker.see_trailing(&t, at) {
            self.report(f, None, None);
        }
    }

    /// `emsg` de période `period` : v0 rapporté à `v0` (instant de présentation, 90 kHz), v1
    /// passé par la ligne de temps `v1` (piste de référence).
    fn place_emsg(
        &mut self,
        emsg: &[ma_bmff::Emsg],
        period: u32,
        v0: Option<i64>,
        v1: Option<Timeline>,
    ) {
        let mut notices = Vec::new();
        for e in emsg {
            if let Some(check) = &mut self.inband {
                check.see(e);
            }
            let time = emsg_time(e, v0, |t, ts| {
                v1.and_then(|tl| tl.common_at(i128::from(t), ts))
            });
            self.events.emsg(e, period, time, &mut notices);
        }
        self.notify(&notices);
    }

    /// Lecture en échec à `from` dans une variante : début du morceau lisible suivant (le
    /// segment perdu est marqué absent, sa suite discontinue, `SEG.MISSING.01`).
    ///
    /// # Errors
    /// L'erreur de la lecture hors variante, pour une autre erreur que réseau, ou sans suite.
    fn resume(
        &self,
        bytes: &BmffBytes<'_>,
        e: &ReadError,
        from: u64,
        table: Option<&SegmentTable>,
    ) -> Result<u64, IndexError> {
        let resumable = table.is_some()
            && matches!(e, ReadError::Io { .. })
            && match bytes.peek_error() {
                Some(IoError::Net { kind, .. }) => kind != NetErrorKind::Cancelled,
                Some(IoError::Truncated { .. }) => true,
                _ => false,
            };
        let next = resumable
            .then(|| self.src.resume_point(from))
            .flatten()
            .filter(|&n| n > from);
        let Some(next) = next else {
            return Err(read_error(bytes, e));
        };
        let _ = bytes.take_error();
        Ok(next)
    }

    /// `moov` de premier niveau à `from` (derrière au plus trois `ftyp`, `free`, `skip`), autre
    /// que celui du film : début de l'init, offset et fin du `moov`.
    fn moov_ahead(
        &self,
        bytes: &BmffBytes<'_>,
        from: u64,
        end: u64,
    ) -> Result<Option<InitAt>, ReadError> {
        let mut pos = from;
        let mut boxes = String::new();
        for _ in 0..4 {
            let Some(h) = ma_bmff::read_header(bytes, pos, end)? else {
                return Ok(None);
            };
            if h.size_invalid() || h.size < u64::from(h.header_len) {
                return Ok(None);
            }
            match &h.kind {
                b"moov" if Some(h.offset) == self.first_moov => return Ok(None),
                b"moov" => {
                    boxes.push_str("moov");
                    return Ok(Some(InitAt {
                        start: from,
                        moov_at: h.offset,
                        moov_end: h.end().min(end),
                        boxes,
                    }));
                }
                b"ftyp" | b"free" | b"skip" => {
                    boxes.push_str(&ma_bmff::fourcc_text(h.kind));
                    boxes.push('+');
                    pos = h.end();
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// Nouvel init `[start, moov_end)` (`moov` à `moov_at`) lu pendant la lecture des fragments
    /// (segment `segment`) : arbre et film lus à part (octets lâchés au retour), constats versés ;
    /// le lecteur prend ses `trex`, le contrôleur repart de lui (ancien fini : `sidx` en
    /// attente jugés) ; ses pistes sont associées à celles du film ([`associate`] : même
    /// `track_ID`, ou seule vidéo, seul audio de part et d'autre), qui gardent leur identifiant
    /// public ; chaque piste vidéo lue garde ses entrées et y ajoute celles de la sienne (entrées
    /// identiques et de même codec partagées ; au plus [`MAX_TRACK_ENTRIES`]), ses échantillons
    /// suivants rapportés à elles, sa ligne de temps remplacée ; son codec peut changer
    /// (`mp4-init-change-track` raison `codec`, information ; [`Self::change_codec`] au 1er
    /// échantillon) ; une vidéo absente du nouvel init, d'un codec non lu, ou en clair et que cet
    /// init chiffre n'a plus d'image (`absent`, `unsupported`, `encrypted`). Les autres
    /// pistes prennent la ligne de temps du nouvel init.
    fn new_init(
        &mut self,
        InitAt {
            start,
            moov_at,
            moov_end,
            boxes,
        }: InitAt,
        segment: Option<u32>,
        (reader, checker): (&mut FragmentReader, &mut FragmentChecker),
        runs: &mut [VideoRun<'_>],
        followers: &mut [Follower<'_>],
        timelines: &mut [Timeline],
    ) -> Result<(), IndexError> {
        let limits = self.limits.clone();
        // Tout l'init lu (boîtes devant le `moov` comprises) tient dans la limite : une grosse
        // boîte devant le `moov` n'est jamais chargée en mémoire.
        let size = moov_end.saturating_sub(start);
        if size > limits.max_box_bytes {
            let m = Message::new(
                &ma_bmff::messages::MP4_BOX_READ_LIMIT,
                Severity::Warning,
                Family::Mp4,
                STRUCTURE_SUB,
            )
            // Boîtes lues ensemble (`ftyp+free+moov`…) et leur taille totale.
            .param("box", Param::Text(boxes))
            .param("size", Param::UInt(size))
            .param("limit", Param::UInt(limits.max_box_bytes))
            .at(start);
            self.warn(with_segment(m, segment));
            return Ok(());
        }
        let mut ib = BmffBytes::new(self.src, self.cancel);
        ib.fetch(start, moov_end - start)
            .map_err(|e| read_error(&ib, &e))?;
        let tree = read_tree(&ib, start..moov_end, &limits, self.cancel)
            .map_err(|e| read_error(&ib, &e))?;
        for f in &tree.findings {
            self.report(f, segment, None);
        }
        let mut movie =
            parse_movie(&ib, &tree, &limits, self.cancel).map_err(|e| read_error(&ib, &e))?;
        // Ancien contrôleur fini sous l'ancienne route, puis constats du nouveau film sous la
        // sienne (ceux de l'arbre, ci-dessus, ne visent aucune piste).
        for f in &checker.finish() {
            self.report(f, None, None);
        }
        self.index.structure.add_movie(moov_at, &movie);
        reader.set_movie(&movie);
        // Boîtes de l'init, `moov` compris : jugées ci-dessus.
        reader.set_judged(moov_at.saturating_add(1));
        let cmaf = movie.ftyp.as_ref().is_some_and(ma_bmff::Brands::is_cmaf);
        *checker = FragmentChecker::new(Some(&movie), cmaf);
        // Lecteur et contrôleur des fragments suivent les `track_ID` du fichier ; la suite, les
        // identifiants publics.
        let unknown = self.route(&mut movie, runs, followers);
        for f in &movie.findings {
            self.report(f, segment, None);
        }
        // Nouvel init : les points d'accès sont rangés sous la période de chaque échantillon.
        self.decl_check.set_movie(&tree, &movie, None, segment);
        self.init_videos(&movie, moov_at, segment, runs);
        self.init_others(&movie, moov_at, segment, (followers, timelines));
        for id in unknown {
            if !self.declared.contains(&id) && self.unknown_tracks.insert(id) {
                self.warn(init_change_message(id, "new", moov_at, segment));
            }
        }
        Ok(())
    }

    /// Associe les pistes du nouvel init `movie` à celles du film ([`associate`]) : ses pistes
    /// associées passent sous leur identifiant public, les `traf` suivants aussi
    /// ([`Routes::apply`]) ; une piste sans association qui porte l'identifiant public d'une autre
    /// est retirée de `movie`. Rend les `track_ID` sans association.
    fn route(
        &mut self,
        movie: &mut ma_bmff::Movie,
        runs: &[VideoRun<'_>],
        followers: &[Follower<'_>],
    ) -> Vec<u32> {
        let public: HashSet<u32> = runs
            .iter()
            .map(|r| r.tp.conf.track_id)
            .chain(followers.iter().map(|f| f.row.pid))
            .collect();
        let mut target = vec![None; movie.tracks.len()];
        let mut routes = HashMap::new();
        for (k, id) in associate(&movie.tracks, runs, followers) {
            target[k] = Some(id);
            // `track_ID` répété dans l'init : la vidéo d'abord (ordre de `associate`).
            routes.entry(movie.tracks[k].track_id).or_insert(id);
        }
        let mut unknown = Vec::new();
        for (t, to) in movie.tracks.iter_mut().zip(&target) {
            match to {
                Some(id) => t.track_id = *id,
                None => unknown.push(t.track_id),
            }
        }
        let mut k = 0;
        movie.tracks.retain(|t| {
            k += 1;
            target[k - 1].is_some() || !public.contains(&t.track_id)
        });
        self.routes = Some(Routes {
            public: routes,
            nobody: (0..=u32::MAX).find(|id| !public.contains(id)).unwrap_or(0),
        });
        unknown
    }

    /// Nouvel init `movie` (`moov` à `moov_at`, segment `segment`), vidéos lues : voir
    /// [`Self::new_init`]. Vidéo absente, d'un codec non lu, ou en clair jusqu'ici et chiffrée par
    /// cet init : détachée (ses `traf` suivants ne sont pas indexés) jusqu'à un init qui la rend.
    fn init_videos(
        &mut self,
        movie: &ma_bmff::Movie,
        moov_at: u64,
        segment: Option<u32>,
        runs: &mut [VideoRun<'_>],
    ) {
        let systems = drm_systems(&movie.pssh);
        for vr in runs.iter_mut() {
            let id = vr.tp.conf.track_id;
            let track = movie
                .tracks
                .iter()
                .find(|t| t.track_id == id && &t.handler == b"vide");
            let conf = track.and_then(|t| video_conf(t).ok());
            let (Some(track), Some(conf)) = (track, conf) else {
                vr.detached = true;
                vr.encrypted_init = false;
                let reason = if track.is_some() {
                    "unsupported"
                } else {
                    "absent"
                };
                self.warn(init_change_message(id, reason, moov_at, segment));
                continue;
            };
            // Piste en clair que cet init chiffre : ses entrées ne rejoignent pas la piste, dont les
            // images en clair restent lisibles.
            if conf.encrypted() && !vr.tp.conf.encrypted() {
                vr.detached = true;
                vr.timeline = Timeline::of(track, movie.timescale);
                if !std::mem::replace(&mut vr.encrypted_init, true) {
                    if let Some(m) = encrypted_message(track, &systems, "part") {
                        self.warn(with_segment(m, segment));
                    }
                    self.warn(init_change_message(id, "encrypted", moov_at, segment));
                }
                continue;
            }
            vr.encrypted_init = false;
            vr.detached = false;
            if conf.codec != vr.codec {
                vr.codec = conf.codec;
                self.warn(init_change_message(id, "codec", moov_at, segment));
            }
            let mut merged = (*vr.tp.conf).clone();
            let mut map = Vec::with_capacity(conf.entries.len());
            let mut limited = false;
            for e in conf.entries {
                let same = |x: &EntryConf| {
                    (x.codec, x.length_size, &x.params, x.encrypted, x.usable)
                        == (e.codec, e.length_size, &e.params, e.encrypted, e.usable)
                        && (x.timescale, &x.hdr) == (e.timescale, &e.hdr)
                };
                let k = match merged.entries.iter().position(same) {
                    Some(k) => k + 1,
                    None if merged.entries.len() < MAX_TRACK_ENTRIES => {
                        merged.entries.push(e);
                        merged.entries.len()
                    }
                    None => {
                        limited = true;
                        0
                    }
                };
                map.push(u32::try_from(k).unwrap_or(0));
            }
            if merged != *vr.tp.conf {
                let merged = Arc::new(merged);
                self.index.set_conf(Arc::clone(&merged));
                vr.tp.conf = merged;
            }
            if limited {
                self.warn(init_change_message(id, "entries", moov_at, segment));
            }
            self.decl_check.map_entries(id, &map);
            vr.entry_map = Some(map);
            vr.timeline = Timeline::of(track, movie.timescale);
        }
    }

    /// Nouvel init `movie`, autres pistes : présente, elle prend la ligne de temps du nouvel
    /// init, et sa nouvelle nature quand son codec change (ligne de piste réécrite,
    /// `mp4-init-change-track` raison `config`) ; absente, elle est détachée (`absent` ; ses
    /// `traf` suivants ne sont pas indexés, jamais sur l'ancienne ligne de temps) jusqu'à un
    /// init qui la rend. Une piste du nouvel init que le film n'a pas n'est pas indexée (`new`,
    /// une fois par piste, voir [`Self::new_init`]).
    fn init_others(
        &mut self,
        movie: &ma_bmff::Movie,
        moov_at: u64,
        segment: Option<u32>,
        (followers, timelines): (&mut [Follower<'_>], &mut [Timeline]),
    ) {
        for (k, f) in followers.iter_mut().enumerate() {
            let id = f.row.pid;
            let Some(t) = movie.tracks.iter().find(|t| t.track_id == id) else {
                if !f.detached {
                    f.detached = true;
                    self.warn(init_change_message(id, "absent", moov_at, segment));
                }
                continue;
            };
            f.detached = false;
            let (kind, unit) = classify(t);
            if (kind, unit) != (f.row.kind, f.row.unit) {
                f.row.kind = kind;
                f.row.unit = unit;
                f.set_events(t);
                // Base jetée ou écrivain arrêté : la passe s'arrêtera au prochain contrôle.
                let _ = self.index.store().put_tracks(vec![f.row.clone()]);
                self.warn(init_change_message(id, "config", moov_at, segment));
            }
            let tl = Timeline::of(t, movie.timescale);
            f.set_timeline(tl);
            if let Some(slot) = timelines.get_mut(k) {
                *slot = tl;
            }
        }
    }

    /// Échantillon `at.s` d'une piste chiffrée, résolu d'après les tables seules (MP4.ENC.01 :
    /// aucun octet lu) : point d'accès d'après `stss` (ou les drapeaux du fragment), image I
    /// (un échantillon synchrone est intra), point d'accès `Intra` à GOP non dit fermé (ni le type de NAL ni le GOP ne sont lus) ;
    /// sinon image P, sans point d'accès (« P si inconnu », comme `AuMeta` de `ma-es`).
    fn table_sample(&mut self, tp: &mut TrackPass, at: &HeadAt<'_>) {
        let HeadAt {
            s,
            pts,
            period,
            ahead_min,
            after_gap,
            ..
        } = *at;
        let k = tp.next_rank();
        let sample = tp.sample(k, s, period, after_gap);
        let entry = tp.conf.entry(s.entry).filter(|_| s.entry <= 0xFFFF);
        let params = entry.is_some_and(|e| !e.params.is_empty());
        let meta = AuMeta {
            picture: if s.sync {
                PictureType::I
            } else {
                PictureType::P
            },
            rap: if s.sync {
                // GOP non lu : jamais affirmé fermé (une image `stss` HEVC peut être un CRA).
                RapClass::Intra {
                    closed_gop: false,
                    broken_link: false,
                }
            } else {
                RapClass::None
            },
            ..AuMeta::default()
        };
        // Typage des tables, pas une mesure : jamais jugé (`rap` `None`).
        let d = tp.builder.resolved();
        tp.decl_seen.push(DeclSeen {
            sample,
            rap: None,
            picture: meta.picture,
            decode_idx: d,
            nal_type: 0,
            in_fragment: k >= tp.tables_end,
            pic_struct: None,
        });
        tp.builder
            .resolve(sample, pts, Some(&meta), params, ahead_min);
        self.done += 1;
        if entry.is_none() {
            self.bad_entry(tp, k, s.entry);
        }
    }

    /// Tête de l'échantillon `at.s` lue dans `window` (octets à partir de `at.base`), poussée
    /// au découpeur ; AU rendues résolues.
    fn sample_head(
        &mut self,
        tp: &mut TrackPass,
        framer: &mut dyn AuFramer,
        at: &HeadAt<'_>,
        window: &[u8],
    ) -> Result<(), IndexError> {
        let HeadAt {
            s,
            pts,
            period,
            ahead_min,
            base,
            after_gap,
        } = *at;
        let k = tp.next_rank();
        let sample = tp.sample(k, s, period, after_gap);
        let conf = Arc::clone(&tp.conf);
        let entry = conf.entry(s.entry).filter(|_| s.entry <= 0xFFFF);
        let params = entry.is_some_and(|e| !e.params.is_empty());
        // Attente bornée (S4) : au plafond, les plus anciens sont résolus sans AU.
        if tp.starts.len() >= MAX_PENDING {
            while tp.starts.len() >= MAX_PENDING / 2 {
                tp.resolve_next(None);
            }
            self.step(tp, false)?;
        }
        tp.starts.push_back(Pushed {
            conv: tp.conv,
            sample,
            pts,
            ahead_min,
            params,
            entry: s.entry,
        });
        debug_assert!(
            tp.starts.len() <= MAX_PENDING,
            "{} en attente",
            tp.starts.len()
        );
        self.done += 1;
        let Some(entry) = entry else {
            // Entrée absente : rien n'est analysé, l'AU sera refusée à la lecture ; résolu tout de
            // suite s'il est seul en attente (aucune AU du découpeur à attendre).
            if tp.starts.len() == 1 {
                tp.resolve_next(None);
            }
            self.bad_entry(tp, k, s.entry);
            return Ok(());
        };
        let wlen = window.len();
        let lo = usize::try_from(s.offset - base).unwrap_or(wlen).min(wlen);
        let hi = usize::try_from(s.offset + u64::from(s.size) - base)
            .unwrap_or(wlen)
            .min(wlen);
        // Jeux donnés au découpeur : à l'entrée qui change, ou après des jeux du flux (S2).
        let insert = (s.sync || tp.given.is_none()) && (tp.given != Some(s.entry) || tp.inband);
        let src = self.src;
        let mut fetch = |at: u64, len: usize| {
            let mut v = vec![0u8; len];
            read_full(src, at, &mut v).map(|()| v)
        };
        let unit_head = head_of(entry.codec, s, entry, &window[lo..hi], insert, &mut fetch)?;
        if unit_head.inserted {
            tp.given = Some(s.entry);
            tp.inband = false;
        }
        tp.inband |= unit_head.inband;
        if unit_head.units_cut && !tp.reported.units {
            tp.reported.units = true;
            let m = Message::new(
                &MP4_HEAD_UNITS_LIMIT,
                Severity::Warning,
                Family::Mp4,
                SAMPLES_SUB,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .on_track(tp.conf.track_id)
            .param("sample", Param::UInt(k + 1))
            .param("limit", Param::UInt(MAX_HEAD_UNITS as u64));
            self.warn(m);
        }
        for sp in &unit_head.spans {
            tp.spans.push_back(Span {
                conv: tp.conv + sp.conv,
                ..*sp
            });
        }
        tp.param_at = tp.pushed_at(s.entry, &sample);
        let mut aus = Vec::new();
        let mut evs = Vec::new();
        for part in unit_head.bytes.chunks(PUSH_BLOCK) {
            framer.push(part, &mut aus);
            let pushed = PushedAt::of(&tp.starts, tp.builder.resolved(), tp.param_at);
            let decl = (&mut self.decl_check, &pushed);
            take_events(framer, &mut tp.events, &tp.spans, &mut evs, decl);
            tp.add_aus(&mut aus);
            let added = tp.builder.resolved();
            tp.events.bound(added);
        }
        tp.conv += unit_head.bytes.len() as u64;
        tp.trim_spans();
        Ok(())
    }
}

/// Anticipation de chacune de `n` pistes non vidéo : part égale de [`OTHERS_AHEAD`], entre
/// [`OTHER_AHEAD_MIN`] et [`AHEAD`] (une ou deux pistes : [`AHEAD`], comme avant).
pub(super) fn others_ahead(n: usize) -> usize {
    (OTHERS_AHEAD / n.max(1)).clamp(OTHER_AHEAD_MIN, AHEAD)
}

/// Rangs des pistes non vidéo à vider sans attendre la vidéo pour que la somme des arriérés
/// retombe sous [`FOLLOW_TOTAL_BACKLOG`] : les plus chargées d'abord (sans effet sur les statuts
/// d'alignement : l'horizon d'une piste reste le minimum de sa fenêtre).
fn backlog_flush(followers: &[Follower<'_>]) -> Vec<usize> {
    let mut total: usize = followers.iter().map(|f| f.ahead.backlog()).sum();
    if total <= FOLLOW_TOTAL_BACKLOG {
        return Vec::new();
    }
    let mut by_size: Vec<usize> = (0..followers.len()).collect();
    by_size.sort_by_key(|&k| std::cmp::Reverse(followers[k].ahead.backlog()));
    let mut out = Vec::new();
    for k in by_size {
        if total <= FOLLOW_TOTAL_BACKLOG {
            break;
        }
        total -= followers[k].ahead.backlog();
        out.push(k);
    }
    out
}

/// Piste de référence d'un fragment et sa ligne de temps : 1re vidéo lue présente, sinon 1re
/// piste connue présente (toutes ses `traf` du `moof` comptent).
fn fragment_reference(
    frag: &Fragment,
    runs: &[VideoRun<'_>],
    followers: &[Follower<'_>],
    timelines: &[Timeline],
) -> Option<(u32, Timeline)> {
    let present = |id: u32| {
        frag.trafs
            .iter()
            .any(|t| t.track_id == id && !t.samples.is_empty())
    };
    runs.iter()
        .find(|r| !r.detached && present(r.tp.conf.track_id))
        .map(|r| (r.tp.conf.track_id, r.timeline))
        .or_else(|| {
            frag.trafs
                .iter()
                .filter(|t| !t.samples.is_empty())
                .find_map(|t| {
                    followers
                        .iter()
                        .position(|f| f.row.pid == t.track_id && !f.detached)
                        .and_then(|k| timelines.get(k))
                        .map(|tl| (t.track_id, *tl))
                })
        })
}

/// Plus petit instant de présentation (horloge commune) des échantillons de la piste `id` du
/// fragment.
fn fragment_start(frag: &Fragment, id: u32, tl: &Timeline) -> Option<i64> {
    frag.trafs
        .iter()
        .filter(|t| t.track_id == id)
        .flat_map(|t| &t.samples)
        .map(|s| tl.common(s.dts, s.cts_offset))
        .min()
}

/// Piste de référence des `emsg` du fragment `frag` (versions 0 et 1, voir `super::events`) :
/// celle qui les porte (piste du fragment, vidéo d'abord, [`fragment_reference`]) si elle a une
/// liste d'édition, sinon la 1re vidéo (à défaut, celle qui les porte, puis la 1re autre piste).
fn emsg_reference(
    frag: &Fragment,
    runs: &[VideoRun<'_>],
    followers: &[Follower<'_>],
    timelines: &[Timeline],
) -> Option<(u32, Timeline)> {
    let carrier = fragment_reference(frag, runs, followers, timelines);
    if let Some(c) = carrier.filter(|c| c.1.shifted()) {
        return Some(c);
    }
    runs.first()
        .map(|r| (r.tp.conf.track_id, r.timeline))
        .or(carrier)
        .or_else(|| {
            followers
                .first()
                .zip(timelines.first())
                .map(|(f, tl)| (f.row.pid, *tl))
        })
}

/// Ligne de temps de la piste de référence du film (1re vidéo lue, sinon 1re autre piste) :
/// celle des instants absolus (`emsg` version 1 après le dernier fragment).
fn film_timeline(runs: &[VideoRun<'_>], timelines: &[Timeline]) -> Option<Timeline> {
    runs.first()
        .map(|r| r.timeline)
        .or_else(|| timelines.first().copied())
}

// Secondes d'une ligne (affichage) : instants de 90 kHz exacts en `f64` jusqu'à 2^53 ticks.
#[allow(clippy::cast_precision_loss)]
/// Ligne de la liste des fragments pour `frag`, de période `period` ; calculée avant que ses
/// échantillons soient versés aux pistes (rang de la 1re image).
fn fragment_row(
    frag: &Fragment,
    period: u32,
    runs: &[VideoRun<'_>],
    followers: &[Follower<'_>],
    timelines: &[Timeline],
) -> FragmentRow {
    let traf_of = |id: u32| {
        frag.trafs
            .iter()
            .find(|t| t.track_id == id && !t.samples.is_empty())
    };
    let reference = fragment_reference(frag, runs, followers, timelines);
    let ref_traf = reference.and_then(|(id, _)| traf_of(id));
    let (start_s, decode_s, duration_s) = reference.map_or((None, None, None), |(id, tl)| {
        let samples = || {
            frag.trafs
                .iter()
                .filter(move |t| t.track_id == id)
                .flat_map(|t| &t.samples)
        };
        let start = fragment_start(frag, id, &tl);
        let first = samples().map(|s| s.dts).min().unwrap_or(0);
        let end = samples()
            .map(|s| s.dts.saturating_add(u64::from(s.duration)))
            .max()
            .unwrap_or(first);
        let ticks = |v: i64| v as f64 / 90_000.0;
        (
            start.map(ticks),
            Some(ticks(tl.common(first, 0))),
            Some(ticks(tl.duration_common(first, end))),
        )
    });
    let first_frame = runs.first().filter(|r| !r.detached).and_then(|r| {
        traf_of(r.tp.conf.track_id)?;
        if r.ahead.ended {
            return None;
        }
        u32::try_from(r.tables_total + r.ahead.pushed).ok()
    });
    FragmentRow {
        index: frag.index,
        range: frag.range.clone(),
        moof_offset: frag.moof_offset,
        sequence: frag.sequence,
        period,
        tracks: frag.trafs.iter().map(|t| t.track_id).collect(),
        start_s,
        duration_s,
        samples: u32::try_from(frag.trafs.iter().map(|t| t.samples.len()).sum::<usize>())
            .unwrap_or(u32::MAX),
        emsg: u32::try_from(frag.emsg.len()).unwrap_or(u32::MAX),
        first_frame,
        decode_s,
        track: reference.map(|(id, _)| id),
        tfdt: ref_traf.is_some_and(|t| t.tfdt.is_some()),
        rap: ref_traf
            .and_then(|t| t.samples.first())
            .is_some_and(|x| x.sync),
        sidx: !frag.sidx.is_empty(),
        ranks: None,
        moof_rank: None,
    }
}

/// En-têtes de 1er niveau lus par lots pour ranger les fragments.
const RANK_BATCH: u32 = 1024;

/// Rangs de 1er niveau des fragments d'un fichier (pas d'une variante) : parcours des en-têtes
/// d'une boîte à la suivante, au fil des fragments (en-têtes seulement, jamais la charge d'un
/// `mdat`) ; abandonné au 1er écart (boîte à cheval sur un fragment, en-tête illisible, plus
/// de `max_boxes` boîtes), les fragments suivants n'ont pas de rang.
struct TopRanks {
    pos: u64,
    rank: u32,
    ok: bool,
}

impl TopRanks {
    /// Parcours d'un fichier (`ok`), ou aucun rang (variante).
    fn new(ok: bool) -> TopRanks {
        TopRanks {
            pos: 0,
            rank: 0,
            ok,
        }
    }

    /// Rangs de `frag` (qui finit à `end`) dans `row`.
    fn rank(
        &mut self,
        src: &dyn ByteSource,
        frag: &Fragment,
        end: u64,
        row: &mut FragmentRow,
        limits: &Limits,
    ) {
        let first = self.to(src, frag.range.start, limits);
        row.moof_rank = self.to(src, frag.moof_offset, limits);
        row.ranks = first.zip(self.to(src, end, limits)).map(|(a, b)| a..b);
    }

    /// Rang de la boîte de 1er niveau à `target` (ou de la suivante si `target` est la fin de
    /// la source) ; `None` si le parcours ne tombe pas sur `target`.
    fn to(&mut self, src: &dyn ByteSource, target: u64, limits: &Limits) -> Option<u32> {
        if target < self.pos {
            self.ok = false;
        }
        let len = src.len();
        while self.ok && self.pos < target {
            let Ok(list) = top_level(src, self.pos..target, RANK_BATCH, limits) else {
                self.ok = false;
                break;
            };
            if list.is_empty() {
                self.ok = false;
            }
            for (h, st) in list {
                let end = h.end();
                if (end > target && target < len)
                    || matches!(st, BoxState::Invalid { .. })
                    || end <= self.pos
                {
                    self.ok = false;
                    break;
                }
                self.pos = end.min(target);
                self.rank = self.rank.saturating_add(1);
            }
            if self.rank >= limits.max_boxes {
                self.ok = false;
            }
        }
        self.ok.then_some(self.rank)
    }
}

/// Réglages de la passe : syntaxe, bornes de `ma-bmff`, discontinuités, liste des fragments.
struct PassSettings {
    syntax: SyntaxLevel,
    limits: Limits,
    disc: Arc<Discontinuities>,
    table: Option<Arc<SegmentTable>>,
    fragments: Arc<FragmentList>,
    fragmented: bool,
    guard: Option<WorkspaceGuard>,
    soft: Arc<[u64]>,
    iframes_only: bool,
    /// Fragment seul (voir `Pass::lone`).
    lone: Option<Lone>,
    /// Contrôles déclaré/mesuré.
    declared: DeclaredOptions,
    /// Voir `Pass::inband`.
    inband: Option<InbandCheck>,
}

/// Fragment seul vu dans la tête.
struct Lone {
    /// Chemin du fragment local (init suggéré dans son dossier par la passe).
    path: Option<PathBuf>,
}

/// Passe d'indexation (voir le module) ; les messages vont dans `Store::message_sink()` (ceux
/// de la syntaxe dans l'analyse `syntax_run`, close ici).
fn run(
    io: &BlockCache<Source>,
    head: Vec<u8>,
    health: &SourceHealth,
    index: &BmffIndex,
    cancel: &AtomicBool,
    syntax_run: Result<Option<RunId>, StoreError>,
    settings: PassSettings,
) -> Result<(), IndexError> {
    let mut pass = Pass {
        src: io.source(),
        index,
        cancel,
        syntax: settings.syntax,
        sinks: Sinks::new(index.store(), syntax_run?),
        limits: settings.limits,
        total: 0,
        done: 0,
        frag_done: None,
        disc: settings.disc,
        table: settings.table,
        first_moov: None,
        fragments: settings.fragments,
        fragmented: settings.fragmented,
        declared: HashSet::new(),
        events: Mp4Events::new(None),
        events_written: Instant::now(),
        guard: settings.guard,
        units_written: 0,
        soft: settings.soft,
        iframes_only: settings.iframes_only,
        unknown_tracks: HashSet::new(),
        routes: None,
        lone: settings.lone,
        lone_tracks: None,
        relabel: false,
        decl_check: DeclaredChecker::new(settings.declared),
        inband: settings.inband,
    };
    let r = index_all(&mut pass, head, health);
    if let Err(e) = &r {
        let status = if matches!(e, IndexError::Cancelled) {
            RunStatus::Cancelled
        } else {
            RunStatus::Failed
        };
        // Constats de ce qui a été indexé, aucun d'agrégat (indexation incomplète).
        pass.finish_declared(false);
        pass.report_lost();
        pass.report_inband(false);
        let _ = pass.sinks.flush();
        let _ = pass.sinks.end(status, 0);
    }
    r
}

/// Lit le 1er `moov` de premier niveau en entier (gardé dans `bytes`), sauf au-delà de
/// `Limits::max_box_bytes` (`mp4-box-read-limit`) ; rend son offset et sa fin (`None` sans
/// `moov`).
fn fetch_moov(
    pass: &mut Pass<'_>,
    bytes: &mut BmffBytes<'_>,
    limits: &Limits,
) -> Result<Option<(u64, u64)>, IndexError> {
    let moov = find_moov(bytes, limits).map_err(|e| read_error(bytes, &e))?;
    if let Some((at, size)) = moov {
        if size <= limits.max_box_bytes {
            bytes.fetch(at, size).map_err(|e| read_error(bytes, &e))?;
        } else {
            let m = Message::new(
                &ma_bmff::messages::MP4_BOX_READ_LIMIT,
                Severity::Warning,
                Family::Mp4,
                STRUCTURE_SUB,
            )
            .param("box", Param::Text("moov".to_owned()))
            .param("size", Param::UInt(size))
            .param("limit", Param::UInt(limits.max_box_bytes))
            .at(at);
            pass.warn(m);
        }
    }
    Ok(moov.map(|(at, size)| (at, at.saturating_add(size))))
}

/// Le `moov` `[at, end)` a une fille `mvex` (film fragmenté) : en-têtes de ses filles seuls, au
/// plus `Limits::max_boxes`.
fn has_mvex(
    bytes: &BmffBytes<'_>,
    (at, end): (u64, u64),
    limits: &Limits,
) -> Result<bool, ReadError> {
    let mut pos = at.saturating_add(8);
    for _ in 0..limits.max_boxes {
        let Some(h) = ma_bmff::read_header(bytes, pos, end)? else {
            break;
        };
        if &h.kind == b"mvex" {
            return Ok(true);
        }
        if h.size < u64::from(h.header_len) {
            break;
        }
        pos = pos.saturating_add(h.size);
    }
    Ok(false)
}

/// Systèmes DRM des `pssh` du film (MP4.ENC.01) : noms des systèmes reconnus, chacun une fois,
/// dans l'ordre des boîtes, joints par « , » ; nombre de `SystemID` inconnus distincts. Borné
/// par les `pssh` lues (au plus `Limits::max_side_boxes`).
fn drm_systems(pssh: &[ma_bmff::Pssh]) -> DrmSystems {
    let mut names: Vec<&'static str> = Vec::new();
    let mut unknown: HashSet<[u8; 16]> = HashSet::new();
    for p in pssh {
        match ma_bmff::drm_system(&p.system).name() {
            Some(n) if !names.contains(&n) => names.push(n),
            Some(_) => {}
            None => {
                unknown.insert(p.system);
            }
        }
    }
    DrmSystems {
        known: names.len() as u64,
        names: names.join(", "),
        unknown: unknown.len() as u64,
    }
}

/// Systèmes DRM des `pssh` du film ([`drm_systems`]).
struct DrmSystems {
    /// Noms reconnus joints par « , », et leur nombre.
    names: String,
    known: u64,
    /// `SystemID` inconnus distincts.
    unknown: u64,
}

/// Chiffres hexadécimaux (minuscules) d'un identifiant de clé.
fn hex(id: &[u8; 16]) -> String {
    use std::fmt::Write as _;
    id.iter().fold(String::with_capacity(32), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Avertissement `mp4-encrypted` d'une piste chiffrée (1re entrée protégée : schéma, KID par
/// défaut) ; `systems` : [`drm_systems`] du film ; `part` : `all` (piste entière) ou `part` (la
/// partie que chiffre un nouvel init). `None` pour une piste en clair.
fn encrypted_message(track: &Track, systems: &DrmSystems, part: &'static str) -> Option<Message> {
    let p = track.entries.iter().find_map(|e| e.protection.as_ref())?;
    Some(
        Message::new(
            &MP4_ENCRYPTED,
            Severity::Warning,
            Family::Mp4,
            STRUCTURE_SUB,
        )
        .param("track", Param::UInt(u64::from(track.track_id)))
        .on_track(track.track_id)
        .param("scheme", Param::Text(ma_bmff::fourcc_text(p.scheme)))
        .param(
            "kid",
            Param::Text(p.default_kid.as_ref().map_or_else(String::new, hex)),
        )
        .param("kid_known", Param::UInt(u64::from(p.default_kid.is_some())))
        .param("systems", Param::Text(systems.names.clone()))
        .param("known_systems", Param::UInt(systems.known))
        .param("unknown_systems", Param::UInt(systems.unknown))
        .param("part", Param::Text(part.to_owned())),
    )
}

/// Piste vidéo à indexer : piste, configuration, tables.
type VideoPlan = (Track, Arc<TrackConf>, SampleTables);

/// Film et pistes lus (étapes 1 et 2 du module) : timescale du film, vidéos, autres pistes,
/// lecteur et contrôleur des fragments d'un film fragmenté (`mvex`).
type MoviePlan = (
    u32,
    Vec<VideoPlan>,
    Vec<OtherPlan>,
    Option<(FragmentReader, FragmentChecker)>,
);

/// Arbre et film (étapes 1 et 2 du module), constats versés au flux de messages ; `moov` gardé
/// dans `bytes`. Film fragmenté : arbre lu jusqu'au `moov` seulement, les fragments sont lus
/// ensuite, un à un (sinon tous les en-têtes du fichier avant la 1re image).
fn read_film(
    pass: &mut Pass<'_>,
    bytes: &mut BmffBytes<'_>,
    limits: &Limits,
) -> Result<(ma_bmff::BoxTree, ma_bmff::Movie), IndexError> {
    let len = pass.src.len();
    let detected = pass.fragmented;
    let moov = fetch_moov(pass, bytes, limits)?;
    pass.first_moov = moov.map(|m| m.0);
    // Film fragmenté : `mvex` dans le `moov` (vu dans la tête ou non) ; un `moof` vu dans la
    // tête sans `mvex` ne suffit pas (arbre lu en entier, constat plus bas).
    if let Some(m) = moov {
        pass.fragmented = has_mvex(bytes, m, limits).map_err(|e| read_error(bytes, &e))?;
    }
    let tree_end = moov
        .filter(|_| pass.fragmented)
        .map_or(len, |m| m.1)
        .min(len);
    let tree =
        read_tree(&*bytes, 0..tree_end, limits, pass.cancel).map_err(|e| read_error(bytes, &e))?;
    for f in &tree.findings {
        pass.report(f, None, None);
    }
    let movie =
        parse_movie(&*bytes, &tree, limits, pass.cancel).map_err(|e| read_error(bytes, &e))?;
    pass.declared = movie.tracks.iter().map(|t| t.track_id).collect();
    pass.decl_check.set_movie(&tree, &movie, Some(0), None);
    for f in &movie.findings {
        pass.report(f, None, None);
    }
    if let Some((at, _)) = moov {
        pass.index.structure.add_movie(at, &movie);
    }
    pass.index
        .structure
        .set_layout(crate::bmff::FileLayout::of(&tree));
    // Forme affichée alignée sur la décision : `mvex` vu hors de la tête, ou `moof` vu dans la
    // tête sans `mvex`.
    if moov.is_some() && (pass.fragmented != detected || pass.relabel) {
        pass.index.set_kind(match (pass.fragmented, movie.mov) {
            (true, _) => BmffKind::Fragmented,
            (false, true) => BmffKind::Mov,
            (false, false) => BmffKind::Mp4,
        });
    }
    // `moof` sans `mvex` (non conforme) : index des tables seules, fragments signalés.
    let moofs = tree.find(&[*b"moof"]);
    if movie.extends.is_none()
        && let Some(&first) = moofs.first()
    {
        let m = Message::new(
            &MP4_FRAGMENTS_WITHOUT_MVEX,
            Severity::Warning,
            Family::Mp4,
            FRAGMENTS_SUB,
        )
        .param("fragments", Param::UInt(moofs.len() as u64))
        .at(tree.nodes[first as usize].header.offset);
        pass.warn(m);
    }
    Ok((tree, movie))
}

/// Contrôles de conformité du film (MP4.CHECK.02 à 04, `ma_bmff::check_movie`) sur les tables
/// lues, versés au flux de messages (famille `Mp4`). Un constat sur un échantillon d'une vidéo
/// indexée porte son image (`decode_idx` = rang de l'échantillon), sauf pour un échantillon qui
/// n'est pas une image : hors du fichier (ou après lui sur sa piste), ou cité par `stss` au-delà
/// de la piste.
fn check_film(
    pass: &mut Pass<'_>,
    bytes: &BmffBytes<'_>,
    tree: &ma_bmff::BoxTree,
    movie: &ma_bmff::Movie,
    plans: &[VideoPlan],
    others: &[OtherPlan],
) -> Result<(), IndexError> {
    let pairs: Vec<(u32, &SampleTables)> = plans
        .iter()
        .map(|p| (p.0.track_id, &p.2))
        .chain(others.iter().map(|o| (o.track.track_id, &o.tables)))
        .collect();
    let findings = ma_bmff::check_movie(bytes, tree, movie, &pairs, pass.cancel)
        .map_err(|e| read_error(bytes, &e))?;
    let videos: HashSet<u32> = plans.iter().map(|p| p.0.track_id).collect();
    let out_of_file = ma_bmff::messages::MP4_SAMPLE_OUT_OF_FILE.id;
    let cut: HashMap<u32, u64> = findings
        .iter()
        .filter(|f| f.def.id == out_of_file)
        .filter_map(|f| Some((f.track?, f.sample?)))
        .collect();
    for f in &findings {
        let frame = (|| {
            let (track, sample) = (f.track?, f.sample?);
            let not_a_frame = f.def.id == out_of_file
                || f.def.id == ma_bmff::messages::MP4_STSS_OUT_OF_RANGE.id
                || cut.get(&track).is_some_and(|&c| sample >= c);
            if !videos.contains(&track) || not_a_frame {
                return None;
            }
            u32::try_from(sample.checked_sub(1)?).ok()
        })();
        pass.report(f, None, frame);
    }
    for (f, frame) in pass.decl_check.tables(&pairs, pass.cancel) {
        pass.report(&f, None, frame);
    }
    Ok(())
}

/// Au-delà de [`MAX_VIDEO_TRACKS`] vidéos lisibles, les autres perdent leur configuration :
/// listées sans index d'images (`VideoOther`, unités suivies sous le budget commun des pistes non
/// vidéo), constat `mp4-video-tracks-limit`. Les vidéos en clair passent avant les chiffrées
/// (qui ne donnent que l'index de leurs tables), chacune dans l'ordre du `moov` : une vidéo en
/// clair derrière seize chiffrées garde ses images.
fn cap_videos(pass: &mut Pass<'_>, chosen: &mut [(&Track, Option<TrackConf>)]) {
    let readable = chosen.iter().filter(|(_, c)| c.is_some()).count();
    if readable > MAX_VIDEO_TRACKS {
        pass.warn(
            Message::new(
                &MP4_VIDEO_TRACKS_LIMIT,
                Severity::Warning,
                Family::Mp4,
                STRUCTURE_SUB,
            )
            .param("tracks", Param::UInt(readable as u64))
            .param("limit", Param::UInt(MAX_VIDEO_TRACKS as u64)),
        );
        let mut readable: Vec<usize> = (0..chosen.len())
            .filter(|&k| chosen[k].1.is_some())
            .collect();
        // Tri stable : en clair d'abord, ordre du `moov` gardé dans chaque groupe.
        readable.sort_by_key(|&k| chosen[k].1.as_ref().is_some_and(TrackConf::encrypted));
        for &k in readable.iter().skip(MAX_VIDEO_TRACKS) {
            chosen[k].1 = None;
        }
    }
}

/// Film fragmenté (`mvex`) : lecteur et contrôleur des fragments (MP4.CHECK.05 à 07, CMAF
/// d'après les marques du `ftyp`) ; un init CMAF à échantillons est signalé ici, sur les tables
/// lues. `None` sans `mvex`.
fn fragment_pass(
    pass: &mut Pass<'_>,
    tree: &ma_bmff::BoxTree,
    movie: &ma_bmff::Movie,
    plans: &[VideoPlan],
    others: &[OtherPlan],
) -> Option<(FragmentReader, FragmentChecker)> {
    movie.extends.as_ref()?;
    let cmaf = movie.ftyp.as_ref().is_some_and(ma_bmff::Brands::is_cmaf);
    let mut checker = FragmentChecker::new(Some(movie), cmaf);
    let pairs: Vec<(u32, &SampleTables)> = plans
        .iter()
        .map(|p| (p.0.track_id, &p.2))
        .chain(others.iter().map(|o| (o.track.track_id, &o.tables)))
        .collect();
    for f in &checker.init_samples(tree, &pairs) {
        pass.report(f, None, None);
    }
    let mut reader = FragmentReader::new(Some(movie));
    // Boîtes jusqu'au `moov` : jugées par la lecture de l'arbre.
    if let Some(&last) = tree.roots.last() {
        let at = tree.nodes[last as usize].header.offset;
        reader.set_judged(at.saturating_add(1));
    }
    Some((reader, checker))
}

/// Film, tables des pistes vidéo et des autres pistes (étapes 1 et 2 du module) ; les octets du
/// `moov` sont lâchés au retour. Un `track_ID` déjà pris écarte la piste (S5), quelle qu'elle
/// soit ; un film sans vidéo lue s'ouvre quand même (`mp4-no-video`, information).
fn read_movie(pass: &mut Pass<'_>, head: &[u8]) -> Result<MoviePlan, IndexError> {
    let limits = pass.limits.clone();
    let mut bytes = BmffBytes::new(pass.src, pass.cancel);
    bytes.keep(0, head.to_vec());
    let (tree, movie) = read_film(pass, &mut bytes, &limits)?;
    let mut budget = SampleBudget::new(&limits);
    let mut plans: Vec<VideoPlan> = Vec::new();
    let mut others: Vec<OtherPlan> = Vec::new();
    let mut seen = HashSet::new();
    let systems = drm_systems(&movie.pssh);
    // Pistes gardées, dans l'ordre du `moov` ; configuration des vidéos lues.
    let mut chosen: Vec<(&Track, Option<TrackConf>)> = Vec::new();
    for track in &movie.tracks {
        // Identifiant déjà pris (S5) : la piste en double est écartée (l'index, les sources, la
        // garde des pistes chiffrées, la table des pistes et les unités sont par identifiant).
        if !seen.insert(track.track_id) {
            pass.warn(
                Message::new(
                    &MP4_TRACK_ID_DUPLICATE,
                    Severity::Warning,
                    Family::Mp4,
                    STRUCTURE_SUB,
                )
                .param("track", Param::UInt(u64::from(track.track_id)))
                .on_track(track.track_id),
            );
            continue;
        }
        // Piste chiffrée, quelle qu'elle soit (vidéo, audio `enca`…, au-delà du plafond des
        // vidéos) : un avertissement.
        if let Some(m) = encrypted_message(track, &systems, "all") {
            pass.warn(m);
        }
        let conf = if &track.handler == b"vide" {
            video_conf(track)
                .map_err(|format| {
                    pass.warn(
                        Message::new(
                            &MP4_CODEC_UNSUPPORTED,
                            Severity::Info,
                            Family::Mp4,
                            STRUCTURE_SUB,
                        )
                        .param("track", Param::UInt(u64::from(track.track_id)))
                        .on_track(track.track_id)
                        .param("format", Param::Text(ma_bmff::fourcc_text(format))),
                    );
                })
                .ok()
        } else {
            None
        };
        chosen.push((track, conf));
    }
    cap_videos(pass, &mut chosen);
    // Tables des vidéos d'abord (budget d'échantillons commun : une longue piste audio placée
    // avant ne coupe pas la vidéo), puis celles des autres pistes, dans l'ordre du `moov`.
    let mut tables_of = |pass: &mut Pass<'_>, track: &Track| -> Result<SampleTables, IndexError> {
        let tables = sample_tables(&bytes, &tree, track, &limits, &budget, pass.cancel)
            .map_err(|e| read_error(&bytes, &e))?;
        budget.consume(tables.bound());
        pass.index
            .structure
            .add_tables(track.track_id, &tables, limits.max_tracks);
        for f in &tables.findings {
            pass.report(f, None, None);
        }
        Ok(tables)
    };
    for (track, conf) in &mut chosen {
        let Some(conf) = conf.take() else {
            continue;
        };
        let tables = tables_of(pass, track)?;
        plans.push(((*track).clone(), Arc::new(conf), tables));
    }
    for (track, _) in chosen
        .iter()
        .filter(|(t, _)| !plans.iter().any(|p| p.0.track_id == t.track_id))
    {
        let tables = tables_of(pass, track)?;
        let (kind, unit) = classify(track);
        others.push(OtherPlan {
            track: (*track).clone(),
            row: TrackRow {
                pid: track.track_id,
                program: 0,
                stream_type: 0,
                kind,
                unit,
            },
            tables,
        });
    }
    check_film(pass, &bytes, &tree, &movie, &plans, &others)?;
    // Sans vidéo lue : ouvert s'il reste une autre piste (un film sans piste, ou un `moov`
    // absent, reste un échec `NoVideo`).
    if plans.is_empty() && !others.is_empty() {
        pass.warn(
            Message::new(&MP4_NO_VIDEO, Severity::Info, Family::Mp4, STRUCTURE_SUB)
                .param("tracks", Param::UInt(others.len() as u64)),
        );
    }
    let fragments = fragment_pass(pass, &tree, &movie, &plans, &others);
    Ok((movie.timescale, plans, others, fragments))
}

/// Vidéo par défaut (Ruling 31 de M8b) : la 1re vidéo en clair, dans l'ordre du `moov`, qui a
/// des échantillons (dans ses tables, ou à venir dans les fragments d'un film fragmenté), sinon
/// la 1re chiffrée qui en a, sinon la 1re vidéo indexée.
fn default_video(plans: &[VideoPlan], fragmented: bool) -> Option<u32> {
    let has_samples = |p: &&VideoPlan| fragmented || p.2.bound() > 0;
    let pick = |encrypted: bool| {
        plans
            .iter()
            .filter(|p| p.1.encrypted() == encrypted)
            .find(has_samples)
            .map(|p| p.0.track_id)
    };
    pick(false)
        .or_else(|| pick(true))
        .or_else(|| plans.first().map(|p| p.0.track_id))
}

/// Un `moov` de premier niveau précède le 1er `moof` (en-têtes seuls, au plus
/// `Limits::max_boxes`) : la tête prise pour un fragment seul était celle d'un film.
fn moov_before_moof(pass: &Pass<'_>, head: &[u8]) -> Result<bool, IndexError> {
    let len = pass.src.len();
    let mut bytes = BmffBytes::new(pass.src, pass.cancel);
    if pass.src.locality() == Locality::Remote {
        bytes = bytes.read_ahead(FRAGMENT_READ_AHEAD);
    }
    bytes.keep(0, head.to_vec());
    let mut at = 0u64;
    for _ in 0..pass.limits.max_boxes {
        if at.saturating_add(8) > len {
            break;
        }
        bytes.fetch(at, 16).map_err(|e| read_error(&bytes, &e))?;
        let Some(h) = ma_bmff::read_header(&bytes, at, len).map_err(|e| read_error(&bytes, &e))?
        else {
            break;
        };
        match &h.kind {
            b"moov" => return Ok(true),
            b"moof" => return Ok(false),
            _ if h.size < u64::from(h.header_len) => break,
            _ => at = at.saturating_add(h.size),
        }
    }
    Ok(false)
}

/// Fragment seul (MP4.FRAG.01, module `super::fragment_only`) : fragments lus sans film
/// (`FragmentReader::new(None)`, contrôles qui ne demandent pas l'init : `FragmentChecker::new(None,
/// _)`, CMAF d'après le `styp` de chaque segment), liste des fragments et événements publiés,
/// aucune image ; puis [`FragmentOnly`] et `mp4-fragment-no-init` (information).
fn index_lone(
    pass: &mut Pass<'_>,
    head: Vec<u8>,
    health: &SourceHealth,
    path: Option<PathBuf>,
) -> Result<(), IndexError> {
    let src = pass.src;
    let len = src.len();
    pass.index.set_default_video(None);
    pass.fragmented = true;
    pass.lone_tracks = Some(Vec::new());
    let mut heads = BmffBytes::new(src, pass.cancel);
    heads.keep(0, head);
    let mut reader = FragmentReader::new(None);
    let mut checker = FragmentChecker::new(None, false);
    pass.read_fragments(
        (&mut reader, &mut checker),
        &mut [],
        &mut [],
        &mut [],
        &heads,
    )?;
    let tracks = pass.lone_tracks.take().unwrap_or_default();
    pass.index.structure.set_lone_tracks(&tracks);
    // Init suggéré (fragment local) : annulé avec la passe.
    let suggested_init = path.and_then(|p| suggest_for(&p, &tracks, pass.cancel));
    pass.check()?;
    let listed: Vec<String> = tracks.iter().map(u32::to_string).collect();
    pass.warn(
        Message::new(
            &MP4_FRAGMENT_NO_INIT,
            Severity::Info,
            Family::Mp4,
            STRUCTURE_SUB,
        )
        .param("tracks", Param::Text(listed.join(", "))),
    );
    pass.index.set_fragment_only(FragmentOnly {
        tracks,
        suggested_init,
    });
    // Sans vidéo, aucun événement n'est placé : tous écrits sans image.
    pass.events.finish(|_, _| false);
    pass.publish_events(true)?;
    pass.report_lost();
    pass.sinks.flush()?;
    health.revalidate(src)?;
    health.gate(len)?;
    pass.sinks.end(RunStatus::Complete, len)?;
    pass.index.complete()?;
    Ok(())
}

fn index_all(pass: &mut Pass<'_>, head: Vec<u8>, health: &SourceHealth) -> Result<(), IndexError> {
    let src = pass.src;
    let len = src.len();
    if let Some(lone) = pass.lone.take() {
        if !moov_before_moof(pass, &head)? {
            return index_lone(pass, head, health, lone.path);
        }
        // `moov` avant le 1er `moof`, au-delà de la tête : un film, forme corrigée.
        pass.relabel = true;
    }
    let (timescale, plans, others, fragments) = read_movie(pass, &head)?;
    pass.total = plans.iter().map(|p| p.2.bound()).sum::<u64>()
        + others.iter().map(|o| o.tables.bound()).sum::<u64>();
    if !others.is_empty() {
        pass.index
            .store()
            .put_tracks(others.iter().map(|o| o.row.clone()).collect())?;
    }
    pass.index.set_others(others.len());
    pass.events = Mp4Events::new(plans.first().map(|p| p.1.track_id));
    let fragmented = fragments.is_some();
    // Vidéo par défaut, fixée avant toute publication (pas de course entre pistes).
    pass.index
        .set_default_video(default_video(&plans, fragmented));
    for p in &plans {
        pass.index.add_track(Arc::clone(&p.1));
    }
    pass.fragmented = fragmented;
    let mut followers: Vec<Follower<'_>> = others
        .iter()
        .map(|o| {
            let f = Follower::new(o, timescale, len, others_ahead(others.len()));
            if fragmented { f.fragmented() } else { f }
        })
        .collect();
    // Têtes : la tête de la ressource seule reste gardée.
    let mut heads = BmffBytes::new(src, pass.cancel);
    heads.keep(0, head);
    if let Some((mut reader, mut checker)) = fragments {
        // Sans `tfdt`, un fragment continue les tables du `moov` de sa piste (ISO 14496-12).
        let tables = plans
            .iter()
            .map(|p| (p.1.track_id, &p.2))
            .chain(others.iter().map(|o| (o.track.track_id, &o.tables)));
        for (id, t) in tables.filter(|(_, t)| t.bound() > 0) {
            reader.seed_dts(id, t.end_dts(), &pass.limits);
        }
        // fMP4 : toutes les pistes avancent ensemble, fragment par fragment.
        let mut runs: Vec<VideoRun<'_>> = plans
            .iter()
            .map(|(track, conf, tables)| {
                pass.video_run(conf, tables, Timeline::of(track, timescale), true)
            })
            .collect();
        let mut timelines: Vec<Timeline> = others
            .iter()
            .map(|o| Timeline::of(&o.track, timescale))
            .collect();
        pass.read_fragments(
            (&mut reader, &mut checker),
            &mut runs,
            &mut followers,
            &mut timelines,
            &heads,
        )?;
        for vr in &mut runs {
            vr.ahead.close();
            pass.pump(vr, &heads, &mut followers)?;
            pass.finish_video(vr)?;
        }
        for f in &mut followers {
            f.ahead.close();
        }
    } else {
        for (track, conf, tables) in &plans {
            let timeline = Timeline::of(track, timescale);
            pass.track(conf, tables, timeline, &heads, &mut followers)?;
        }
    }
    pass.follow(&mut followers, None)?;
    pass.finish_declared(true);
    // Événements encore en attente : placés d'après l'index complet.
    let index = pass.index;
    let reference = pass.events.reference();
    let mut lookup = Ok(());
    pass.events.finish(|period, t| {
        let Some(v) = reference else {
            return false;
        };
        match frame_at_time(index, ReadLane::Analysis, (v, period, t)) {
            Ok(f) => f.is_some(),
            Err(e) => {
                lookup = Err(e);
                false
            }
        }
    });
    lookup?;
    pass.publish_events(true)?;
    pass.report_lost();
    pass.report_inband(true);
    pass.sinks.flush()?;
    health.revalidate(src)?;
    health.gate(len)?;
    pass.sinks.end(RunStatus::Complete, len)?;
    pass.index.complete()?;
    Ok(())
}

/// Marque la passe terminée à sa sortie, même en panique.
struct PassEnd<'a>(&'a BmffIndex);

impl Drop for PassEnd<'_> {
    fn drop(&mut self) {
        self.0.end_pass();
    }
}

// ------------------------------------------------------------------ média

/// Fichier BMFF ouvert : pistes vidéo de l'index, sources d'AU, syntaxe (voir le module).
pub struct BmffMedia {
    kind: BmffKind,
    index: Arc<BmffIndex>,
    io: Arc<BlockCache<Source>>,
    health: Arc<SourceHealth>,
    cancel: Arc<AtomicBool>,
    worker: Mutex<Worker>,
    closed: AtomicBool,
    /// Lecteur des passes de fond (accès de fond à la syntaxe).
    background: Arc<dyn ReadAt>,
    /// Contrôle de syntaxe et de conformité à la demande.
    syntax: Arc<SyntaxAnalysis>,
    timing: Arc<TimingAnalysis>,
    buffers: Arc<BuffersAnalysis>,
    /// Segments et décomptes des pistes lus par l'alignement.
    facts: ma_align::FactsCache,
    fragments: Arc<FragmentList>,
    /// Variante d'un manifeste (fMP4) : manifeste, variante et table des segments.
    ott: Option<OttMedia>,
    /// Jeton de la session OTT, levé par `close` (requêtes en cours des segments).
    session: Option<Arc<AtomicBool>>,
    /// Borne de l'espace de travail atteinte : la fin d'indexation est `WorkspaceFull`.
    full: Arc<AtomicBool>,
    /// Bornes de lecture (arbre des boîtes de l'interface).
    limits: Limits,
    /// Table des segments d'une variante (ou d'un fragment rouvert avec un init désigné).
    table: Option<Arc<SegmentTable>>,
}

/// Ce qu'une variante fMP4 donne en plus de sa ressource segmentée : partie OTT (sa table fait
/// les discontinuités et la lecture segment par segment), jeton de la session, limites qui
/// touchent un segment reconstitué (HLS.RECON.06 : octet
/// virtuel de début de segment ; un défaut de continuité de fragments levé au 1er fragment d'un
/// tel segment devient un avertissement marqué `reconstructed`).
pub(crate) struct BmffExtras {
    /// Table des segments : discontinuités et lecture segment par segment.
    pub(crate) table: Arc<SegmentTable>,
    /// Partie OTT (manifeste et variante) ; `None` pour un fragment rouvert avec un init désigné
    /// (variante d'un seul segment sans manifeste, Tâche 16).
    pub(crate) ott: Option<OttMedia>,
    pub(crate) session: Arc<AtomicBool>,
    pub(crate) soft_boundaries: Arc<[u64]>,
    /// Playlist I-frame : la fin du `mdat` de chaque segment peut manquer (RFC 8216 §3.3).
    pub(crate) iframes_only: bool,
}

impl BmffMedia {
    /// Le média vient d'un serveur (HTTP, variante d'un manifeste) : le lire en entier le télécharge. Un
    /// fichier d'un partage réseau monté n'en est pas, ni un petit fichier déjà gardé en mémoire.
    #[must_use]
    pub fn downloaded(&self) -> bool {
        let src = self.io.source();
        !matches!(src, Source::File(_)) && !src.is_in_memory() && src.locality() == Locality::Remote
    }

    /// Lance l'indexation de `input` (forme `kind`) sur `store`, réglages de `reader`.
    pub(crate) fn start(
        input: Input,
        kind: BmffKind,
        store: Arc<Store>,
        reader: &BmffReader,
    ) -> BmffMedia {
        let ws = input.workspace;
        // Fragment seul : init suggéré dans le dossier d'un fragment local (Tâche 16).
        let lone = (kind == BmffKind::Fragment).then(|| {
            let path = match &input.location {
                Location::File(p) => Some(p.clone()),
                Location::Url(u) => crate::registry::file_url_path(u),
                _ => None,
            };
            Lone { path }
        });
        Self::launch(
            (input.source, input.head),
            kind,
            store,
            reader,
            (ws, None),
            lone,
        )
    }

    /// Comme [`Self::start`], sur la ressource `file` de tête `head` ; `workspace` : espace de
    /// travail dont la borne est surveillée ; `extras` : variante d'un manifeste.
    pub(crate) fn start_with(
        (file, head): (Source, Vec<u8>),
        kind: BmffKind,
        store: Arc<Store>,
        reader: &BmffReader,
        (workspace, extras): (Option<Arc<Workspace>>, Option<BmffExtras>),
    ) -> BmffMedia {
        Self::launch((file, head), kind, store, reader, (workspace, extras), None)
    }

    /// [`Self::start_with`] ; `lone` : fragment seul (`Some`, init suggéré), indexé sans film.
    fn launch(
        (file, head): (Source, Vec<u8>),
        kind: BmffKind,
        store: Arc<Store>,
        reader: &BmffReader,
        (workspace, extras): (Option<Arc<Workspace>>, Option<BmffExtras>),
        lone: Option<Lone>,
    ) -> BmffMedia {
        let table = extras.as_ref().map(|x| Arc::clone(&x.table));
        let kept_table = table.clone();
        let full = Arc::new(AtomicBool::new(false));
        let guard = workspace.map(|w| WorkspaceGuard::new(w, Arc::clone(&full)));
        let soft = extras
            .as_ref()
            .map_or_else(|| Arc::from([]), |x| Arc::clone(&x.soft_boundaries));
        let cfg = CacheConfig::for_locality(file.locality());
        let len = file.len();
        let syntax = syntax_level(reader.syntax);
        let syntax_run = match syntax {
            SyntaxLevel::Full => store
                .begin_run(RunKind::Syntax, String::new(), len)
                .map(Some),
            SyntaxLevel::IndexOnly => Ok(None),
        };
        let io = Arc::new(BlockCache::new(file, cfg));
        let index = Arc::new(BmffIndex::new(len, store));
        let cancel = Arc::new(AtomicBool::new(false));
        let health = Arc::new(SourceHealth::new());
        let (i, c, flag, h) = (
            Arc::clone(&io),
            Arc::clone(&index),
            Arc::clone(&cancel),
            Arc::clone(&health),
        );
        let fragments = Arc::new(FragmentList::with_cap(reader.max_fragments));
        let settings = PassSettings {
            syntax,
            limits: reader.limits.clone(),
            disc: table
                .as_ref()
                .map_or_else(Discontinuities::empty, |t| t.discontinuities()),
            table,
            fragments: Arc::clone(&fragments),
            fragmented: kind == BmffKind::Fragmented,
            guard,
            soft,
            iframes_only: extras.as_ref().is_some_and(|x| x.iframes_only),
            lone,
            declared: reader.declared,
            inband: extras
                .as_ref()
                .and_then(|x| x.ott.as_ref())
                .and_then(InbandCheck::new),
        };
        let spawned = std::thread::Builder::new()
            .name("ma-index".into())
            .spawn(move || {
                let _ended = PassEnd(&c);
                run(&i, head, &h, &c, &flag, syntax_run, settings)
            });
        let worker = match spawned {
            Ok(t) => Worker {
                thread: Some(t),
                outcome: None,
            },
            Err(e) => {
                index.end_pass();
                Worker {
                    thread: None,
                    outcome: Some(Err(IndexError::Io(IoError::Os(e)))),
                }
            }
        };
        let direct: Arc<dyn ReadAt> = Arc::new(Direct(Arc::clone(&io)));
        let background = background(reader.background_reader.as_ref(), direct);
        let file = BmffFile {
            index: Arc::clone(&index),
            io: Arc::clone(&io),
            health: Arc::clone(&health),
        };
        let syntax = Arc::new(SyntaxAnalysis::bmff(
            reader.syntax,
            file,
            Arc::clone(&background),
            kept_table.clone(),
        ));
        BmffMedia {
            kind,
            index,
            io,
            health,
            cancel,
            worker: Mutex::new(worker),
            closed: AtomicBool::new(false),
            background,
            timing: Arc::new(syntax.timing()),
            buffers: Arc::new(syntax.buffers()),
            syntax,
            facts: ma_align::FactsCache::default(),
            fragments,
            session: extras.as_ref().map(|x| Arc::clone(&x.session)),
            full,
            ott: extras.and_then(|x| x.ott),
            limits: reader.limits.clone(),
            table: kept_table,
        }
    }

    /// Liste des fragments d'un MP4 fragmenté (vide pour un autre fichier), lisible pendant
    /// l'indexation.
    #[must_use]
    pub fn fragments(&self) -> Arc<FragmentList> {
        Arc::clone(&self.fragments)
    }

    /// Index du fichier.
    #[must_use]
    pub fn index(&self) -> &Arc<BmffIndex> {
        &self.index
    }

    /// Liste des fragments, sans copie de l'`Arc`.
    pub(super) fn fragments_list(&self) -> &FragmentList {
        &self.fragments
    }

    /// Source brute (lectures exactes, hors du cache de blocs).
    pub(super) fn raw(&self) -> &Source {
        self.io.source()
    }

    pub(super) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Table des segments (variante, ou fragment rouvert avec un init désigné).
    pub fn segment_table(&self) -> Option<&Arc<SegmentTable>> {
        self.table.as_ref()
    }

    /// Fragment ouvert seul (MP4.FRAG.01) : pistes de ses `tfhd` et init suggéré ; `None` pour
    /// un autre fichier, et avant la fin de la lecture de ses fragments.
    #[must_use]
    pub fn fragment_only(&self) -> Option<&FragmentOnly> {
        self.index.fragment_only()
    }

    fn worker(&self) -> MutexGuard<'_, Worker> {
        self.worker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Source d'AU de la piste vidéo `track` ; `None` si ce n'en est pas (encore) une.
    #[must_use]
    pub fn bmff_source(&self, track: u32) -> Option<BmffAuSource> {
        let conf = self.index.conf(track)?;
        Some(BmffAuSource {
            index: Arc::clone(&self.index),
            conf,
            io: Arc::clone(&self.io),
            health: Arc::clone(&self.health),
        })
    }

    /// Source d'AU d'une piste vidéo non chiffrée.
    fn clear_source(&self, track: u32) -> Option<BmffAuSource> {
        self.bmff_source(track).filter(|s| !s.conf.encrypted())
    }

    /// Attend, au plus `timeout`, la 1re image de la vidéo par défaut
    /// ([`BmffIndex::default_video`], choisie après la lecture du `moov` : la 1re vidéo en clair
    /// qui a des échantillons, sinon la 1re chiffrée) ou la fin de la passe ; rend cette vidéo
    /// dès qu'elle a une image, jamais une autre avant la fin de la passe (une vidéo chiffrée,
    /// indexée sans lecture, publie souvent la première). Passe finie sans image de la vidéo par
    /// défaut : la 1re vidéo qui a une image (en clair d'abord). L'attente totale est bornée par
    /// l'appelant ([`first_frame`]).
    fn wait_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError> {
        let index = &self.index;
        let target_ready = || {
            index
                .default_video()
                .is_some_and(|t| index.published(t) > 0)
        };
        index
            .changed
            .wait_while(timeout, || !index.pass_ended() && !target_ready());
        if target_ready() {
            return Ok(index.default_video());
        }
        let ended = index.pass_ended();
        if !ended {
            return Ok(None);
        }
        let complete = index.progress().complete;
        // Passe en échec : une erreur seulement si aucune image n'a été publiée (les images
        // d'avant l'erreur restent lisibles ; `index_end` rapporte l'erreur).
        if !complete && index.published_total() == 0 {
            return Err(match self.worker().wait() {
                Err(e) => e,
                Ok(()) => IndexError::Io(PANICKED),
            });
        }
        let clear = |t: u32| index.conf(t).is_some_and(|c| !c.encrypted());
        let published: Vec<u32> = index
            .videos()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|&t| index.published(t) > 0)
            .collect();
        Ok(published
            .iter()
            .copied()
            .find(|&t| clear(t))
            .or_else(|| published.first().copied()))
    }
}

impl Drop for BmffMedia {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl MediaFile for BmffMedia {
    /// Forme du film, juste seulement une fois le `moov` lu (`mvex` seul fait un film fragmenté) ;
    /// avant, forme vue dans la tête (des `moof` font alors dire « fragmenté » même sans `mvex`).
    fn format(&self) -> FormatKind {
        FormatKind::Bmff(self.index.decided_kind().unwrap_or(self.kind))
    }

    fn videos(&self) -> Vec<VideoTrack> {
        self.index
            .videos()
            .into_iter()
            .map(|(id, codec)| VideoTrack {
                id,
                codec,
                program: None,
            })
            .collect()
    }

    /// `None` pour une piste chiffrée (MP4.ENC.01 : le moteur ne décode jamais un échantillon
    /// chiffré, même règle que le SAMPLE-AES de M8a).
    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.clear_source(video)
            .map(|s| Arc::new(s) as Arc<dyn AuSource>)
    }

    /// Piste chiffrée : l'index des tables seul, AU refusées.
    fn index_source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        let s = Arc::new(self.bmff_source(video)?) as Arc<dyn AuSource>;
        Some(if self.index.conf(video)?.encrypted() {
            Arc::new(IndexOnly(s)) as Arc<dyn AuSource>
        } else {
            s
        })
    }

    fn progress(&self) -> Progress {
        self.index.progress()
    }

    fn read_bytes(&self, offset: u64, buf: &mut [u8]) -> Option<Result<(), IoError>> {
        Some(self.io.read_exact_at(offset, buf))
    }

    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let r = first_frame(
            &self.closed,
            || self.index.pass_ended(),
            |t| self.wait_frame(t),
        );
        after_wait(&self.closed, r)
    }

    /// Pistes audio et autres alignées par période (`super::align`) ; `time` est le PTS de
    /// l'image dans l'horloge commune, `duration` l'écart à l'image suivante.
    fn frame_at_time(&self, video: u32, seg: u32, time: i64) -> Result<Option<u32>, StoreError> {
        frame_at_time(&self.index, ReadLane::Query, (video, seg, time))
    }

    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        super::align::aligned(&self.index, &self.facts, video, pres_idx)
    }

    /// Fichier sans vidéo lue mais avec au moins une autre piste (`.m4a`, `mp4-no-video`), ou
    /// fragment seul (`mp4-fragment-no-init`) : il s'ouvre, ses pistes et ses unités, ou ses
    /// fragments et ses événements, listés. Sans aucune piste ni fragment : `NoVideo`.
    fn opens_without_video(&self) -> bool {
        self.index.pass_ended()
            && self.index.videos().is_empty()
            && (self.index.others() > 0 || self.index.fragment_only().is_some())
    }

    fn store(&self) -> &Arc<Store> {
        self.index.store()
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(session) = &self.session {
            session.store(true, Ordering::SeqCst);
        }
        // Avant la suppression de la base : le fil du contrôle s'arrête à l'entrée suivante.
        self.syntax.stop();
        self.timing.stop();
        self.buffers.stop();
        self.index.store().discard();
    }

    fn ott(&self) -> Option<&OttMedia> {
        self.ott.as_ref()
    }

    fn bmff(&self) -> Option<&BmffMedia> {
        Some(self)
    }

    fn downloaded(&self) -> bool {
        BmffMedia::downloaded(self)
    }

    /// `offset` : 1er octet de l'échantillon ; `pts`/`dts` : instants du flux (tables, sans liste
    /// d'édition) en 90 kHz ; `size` : octets de l'échantillon.
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        let Some(conf) = self.index.conf(video) else {
            return Ok(None);
        };
        let Some(entry) = self.index.entry(video, decode_idx) else {
            return Ok(None);
        };
        let Some(s) = self.index.sample_on(ReadLane::Nav, video, decode_idx)? else {
            return Ok(None);
        };
        let ts = u64::from(conf.timescale_of(&s));
        let dts = i128::from(s.dts_raw);
        Ok(Some(FrameInfo {
            entry,
            offset: s.offset,
            packet: None,
            pts: Some(to_90k(dts + i128::from(s.cts_offset), ts)),
            dts: Some(to_90k(dts, ts)),
            pts_estimated: false,
            size: s.size,
            damaged: false,
            params: s.params(),
            fields: 1,
            captions: s.captions(),
            integrity: ma_core::Integrity::Whole,
            pts_source: ma_core::StampSource::Read,
            dts_estimated: None,
            reference: false,
            depends_on: None,
        }))
    }

    fn cancel_index(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn index_end(&self) -> Option<Result<(), OpenError>> {
        let mut worker = self.worker();
        if !worker.is_finished() {
            return None;
        }
        Some(worker.settle().map_or(Ok(()), |e| {
            Err(match index_error(e) {
                OpenError::Abandoned if self.full.load(Ordering::Relaxed) => {
                    OpenError::WorkspaceFull
                }
                e => e,
            })
        }))
    }

    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let source = self.clear_source(video)?;
        Some(Arc::new(SyntaxAccess::bmff(
            source,
            Arc::clone(self.index.store()),
        )))
    }

    /// Fichier sans vidéo lue (audio seul, fragment seul) : rien à contrôler.
    fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> {
        let empty = self.index.pass_ended() && self.index.videos().is_empty();
        (!empty).then(|| Arc::clone(&self.syntax))
    }

    fn buffers_analysis(&self) -> Option<Arc<BuffersAnalysis>> {
        Some(Arc::clone(&self.buffers))
    }

    fn timing_analysis(&self) -> Option<Arc<TimingAnalysis>> {
        Some(Arc::clone(&self.timing))
    }

    fn syntax_background(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let source = self.clear_source(video)?;
        let acc = SyntaxAccess::bmff(source, Arc::clone(self.index.store()));
        Some(Arc::new(acc.background(Arc::clone(&self.background))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(conv: u64, len: u64, file: u64, inserted: bool) -> Span {
        Span {
            conv,
            len,
            file,
            inserted,
        }
    }

    #[test]
    fn converted_offsets_map_back_to_the_file() {
        let spans: VecDeque<Span> = [
            span(4, 10, 500, true),
            span(18, 20, 10_000, false),
            span(42, 5, 10_024, false),
        ]
        .into();
        // Code de début avant le 1er morceau, jeu inséré, unité du flux.
        assert_eq!(file_offset(&spans, 0), 500);
        assert_eq!(file_offset(&spans, 7), 500);
        assert_eq!(file_offset(&spans, 20), 10_002);
        assert_eq!(file_offset(&spans, 38), 10_024);
        assert_eq!(file_offset(&spans, 43), 10_025);
        assert_eq!(file_offset(&spans, 99), 10_029);
    }

    /// Segment à `track_ID` neuf par `traf` : ses échantillons coupés sont écartés, seules les
    /// pistes du film sont comptées (mémoire bornée par elles).
    #[test]
    fn beyond_segment_counts_declared_tracks_only() {
        let sample = |offset, size| Sample {
            offset,
            size,
            dts: 0,
            cts_offset: 0,
            duration: 1,
            sync: true,
            entry: 1,
            chunk: 1,
        };
        let mut trafs: Vec<ma_bmff::Traf> = (1..=1_000)
            .map(|track_id| ma_bmff::Traf {
                track_id,
                tfdt: None,
                entry: 1,
                samples: vec![sample(10, 10), sample(90, 20)],
                flag_decl: ma_bmff::FlagDecl::default(),
            })
            .collect();
        let mut beyond = BeyondSegment::default();
        beyond.drop_from(&mut trafs, 5, 100, &HashSet::from([1, 2]));
        assert!(trafs.iter().all(|t| t.samples == [sample(10, 10)]));
        assert_eq!(beyond.tracks, BTreeMap::from([(1, (1, 5)), (2, (1, 5))]));
    }
}
