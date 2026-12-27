//! Unités horodatées des pistes autres que la vidéo analysée (spec M2b §3.2, §10.3, §10.5).
//!
//! # Pistes
//!
//! Tout PID d'ES d'un programme (PMT) qui n'est pas une vidéo analysée devient une piste
//! ([`TrackRow`]), une seule fois par PID (1er programme qui le déclare). Son unité :
//!
//! - **trame audio** pour les 5 codecs reconnus par `ma-es` ([`AudioCodec`]) ;
//! - **section** pour SCTE-35, pour le `stream_type` 0x05 et pour une piste `Data` dont la 1re
//!   charge à PUSI ne commence pas par `00 00 01` (jusque-là, la piste est annoncée `Pes`) ;
//! - **PES** sinon (sous-titres, Teletext, audio non reconnu, vidéo non analysée, données).
//!
//! # Horodatage
//!
//! - **Trame audio** : rattachée au PES qui contient son 1er octet ([`AudioFrame::start`],
//!   jamais l'appel `push` qui l'a rendue). La 1re trame qui commence dans un PES à PTS prend ce
//!   PTS (`Pts`) et pose l'ancre, sauf si un trou sépare le début du PES de celui de la trame ;
//!   les suivantes reçoivent l'ancre plus la durée des trames précédentes (`Derived`, même
//!   fréquence seulement). Un trou depuis la trame précédente, ou une trame `damaged`, fait
//!   oublier l'ancre : les trames suivantes sont **non placées** (`pts33 = None`) jusqu'au PTS
//!   d'un nouveau PES (jamais datées trop tôt). Une dépendante E-AC-3 orpheline (`samples = 0`)
//!   n'ajoute aucune durée.
//! - **PES** : du PUSI au PUSI suivant (ou à la fin) ; `offset` = paquet du PUSI, `size` = octets
//!   d'ES reçus (en-tête PES exclu) ; PTS du PES (`Pts`), sinon instant d'arrivée (`Arrival`).
//! - **Section** : une unité par section complète (`offset` = paquet de son début, `size` =
//!   section entière), instant d'arrivée de son paquet de début, calculé à la lecture de ce
//!   paquet et gardé jusqu'à son émission (même si la section finit plus loin, même après un PCR
//!   à discontinuité ; plusieurs sections peuvent commencer dans le même paquet) ; `damaged` si
//!   son CRC est faux. La section en cours d'assemblage (`SectionAssembler::pending_start`)
//!   borne l'horizon comme un PES ouvert ; abandonnée par l'assembleur, elle est oubliée.
//! - **Instant d'arrivée** (§10.3) : à partir des deux derniers PCR (o0, c0), (o1, c1) du PID de
//!   PCR du programme, `c = c1 + (offset − o1) × (c1 − c0) / (o1 − o0)` si o1 > o0 et c1 > c0,
//!   sinon c1 ; `pts33 = (c / 300) mod 2^33`. Aucun PCR vu : `TimeKind::None`. Un PCR à
//!   `discontinuity_indicator` ouvre une nouvelle base de temps : la paire repart de lui (ni
//!   interpolation ni débit à travers le saut).
//!
//! # Repère de chaque piste (spec M8-0 §6.1)
//!
//! Chaque piste découpe ses propres segments de PTS ([`TrackSegment`]) ; une unité reçoit son
//! instant (`time`) et son segment (`seg`) **à son extraction**, dans le repère de sa piste, sans
//! file d'attente ni vidéo de référence (un programme sans vidéo a des unités horodatées) :
//!
//! - **ouverture d'un segment**, à l'unité même (pas de point d'accès à attendre) :
//!   - toute piste : l'unité commence (paquet de début) dans une **époque PCR** du programme
//!     postérieure à celle du segment courant ([`crate::epochs`] : `discontinuity_indicator`,
//!     PCR qui recule ou saute en avant) ; un segment ne franchit donc jamais la fin d'une
//!     époque ;
//!   - piste à instants PTS (`Pts`, `Derived` : trames audio, PES horodatés) : l'instant de
//!     l'unité recule de plus de `SEGMENT_BACKSTEP` (1 s, comme pour les vidéos) sous le maximum
//!     (`hi`) du segment ; une unité datée par son arrivée (sections, PES sans PTS) n'ouvre un
//!     segment que sur une nouvelle époque ;
//!   - nouvelle base vue par une piste **avant** le 1er PCR de sa nouvelle époque (audio
//!     multiplexé en avance, fichiers mis bout à bout) : le recul de PTS ouvre le segment dans
//!     l'ancienne époque ; si ce segment, ouvert par un recul après le dernier PCR de son époque,
//!     est encore le segment courant quand la nouvelle époque arrive, il y est **reporté** au lieu
//!     d'en ouvrir un autre (une rupture, un segment). Limite : un saut de PTS **en avant** n'ouvre
//!     pas de segment ; les unités de la nouvelle base lues avant le 1er PCR de leur époque
//!     restent alors dans le segment précédent (son `hi` monte, sa fin reste celle de l'époque),
//!     et le segment suivant s'ouvre à la 1re unité de la nouvelle époque. Une discontinuité
//!     **déclarée** hors bande (`IndexOptions::discontinuities`, M8a) lève cette limite : son
//!     époque s'ouvre à l'offset déclaré, avant le 1er PCR, et ces unités y sont placées ; aucun
//!     segment n'est reporté à travers une époque déclarée (la jonction est certaine) ;
//!   - au plus [`MAX_SEGMENTS_PER_TRACK`] segments par piste (fichier hostile) : au-delà, le
//!     dernier continue, sans borne de fin ;
//! - **repère** : l'ancre d'un segment est sa 1re unité horodatée ; `anchor_raw33` = son PTS
//!   brut ; `anchor` = ce PTS brut pour le 1er segment ancré de la piste, sinon la fin la plus
//!   tardive (instant + durée, au moins 1 tick) des unités des segments précédents : les instants
//!   d'une piste croissent d'un segment au suivant (au recul de moins d'1 s près, toléré dans un
//!   segment). Dans un segment, l'instant se déroule d'unité en unité : `time = t_prec +
//!   wrap_diff(pts33, pts33_prec)`, soit `anchor + wrap_diff(pts33, anchor_raw33)` à moins de
//!   2^32 ticks (13 h) de l'ancre ; les requêtes par plage sur `(pid, seg, time)` restent
//!   exactes ;
//! - **unité sans instant** (`pts33` absent) : `time = seg = None`, `seg_hint` = segment
//!   courant de la piste (une nouvelle époque lui ouvre aussi un segment, ancré par la 1re unité
//!   horodatée qui suit ; un segment jamais ancré n'est pas publié) ;
//! - **section sur plusieurs paquets** : son instant (arrivée) et son époque, donc son segment,
//!   sont ceux de son **premier** paquet, même si elle se termine après une rupture de PCR ;
//! - **bornes en position** : `first_offset` = paquet de début de la 1re unité du segment ;
//!   `end_offset` = `min(first_offset du segment suivant, fin de l'époque du segment)`, `None`
//!   tant que les deux manquent ; un segment courant qui sera reporté dans la nouvelle époque
//!   (ci-dessus) n'est pas borné par la fin de l'ancienne. Les segments sont envoyés à l'écrivain avec les unités, dans le
//!   même lot ; le dernier est renvoyé tant qu'il change.
//!
//! # Horizon (spec M8-0 §6.3)
//!
//! Chaque piste a son horizon ([`TrackHorizon`]), dans son propre repère : un couple (segment
//! k, instant t) tel que ses unités des segments antérieurs à k, et celles de k d'instant
//! inférieur à t, sont toutes envoyées. Aucune vidéo n'intervient. Il est envoyé avec les unités
//! (publié une fois le lot validé) et ne recule jamais dans l'ordre (segment, instant). C'est le
//! minimum, dans cet ordre, des bornes des unités que la piste peut encore produire, toutes
//! ramenées dans son segment courant k (instant brut `u` : `t_prec + wrap_diff(u, u_prec)`,
//! comme l'unité elle-même ; segment pas encore ancré : `fin − MARGIN_TICKS`, sa future ancre
//! moins la marge) :
//!
//! - **PES ouvert, section en cours d'assemblage** : son instant brut ;
//! - **piste audio** (audio en retard sur la vidéo), tant que l'indexation n'est pas finie : la
//!   fin de sa dernière trame horodatée, dans le segment de cette trame (sauf piste muette
//!   depuis plus de 2 × `MARGIN_TICKS` de lecture, ou `SILENT_BYTES` sans débit) ;
//! - **unités pas encore lues** (T-STD : leur instant, PTS ou arrivée, n'est jamais avant la
//!   valeur du dernier PCR reçu), tant que l'indexation n'est pas finie :
//!   - PCR dans l'époque de k, et k dans la même base que lui (pas ouvert par un recul de PTS
//!     dans cette époque, ou reporté dans une nouvelle époque) : la valeur du dernier PCR ;
//!     c'est aussi l'horizon d'une piste muette, qui suit donc le PCR ;
//!   - k ouvert par un recul de PTS dans l'époque du PCR (nouvelle base vue en avance) :
//!     `hi(k) − MARGIN_TICKS` (une unité qui reste dans k ne recule pas de plus d'1 s sous `hi`) ;
//!   - PCR d'une époque postérieure à celle de k : si k peut y être reporté (voir
//!     [`TrackSegs::place`]), la valeur du PCR ; sinon la prochaine unité ouvrira k + 1 :
//!     `(k + 1, i64::MIN)` (tout k est envoyé, rien n'est connu de k + 1) ; au plafond de
//!     segments, aucune avance ;
//!   - aucun PCR : `hi(k) − MARGIN_TICKS`.
//!
//! Indexation finie : `(k, i64::MAX)`. Une piste sans aucune unité a `(0, i64::MIN)`.
//!
//! L'horizon porte aussi une **position** (`offset`) : toute unité de la piste dont le paquet de
//! début la précède est envoyée. C'est `min(octets lus, paquet de début de l'unité commencée et
//! pas encore rendue)` (PES ouvert, section en cours d'assemblage, trame audio dont des octets
//! sont reçus), ni au-delà du `first_offset` du segment courant tant qu'il n'est pas ancré (pas
//! encore envoyé, il deviendra candidat d'images d'avant son début, à l'écart près : 1re unité
//! d'une nouvelle époque sans PTS ; une piste dont aucune unité n'a d'instant reste ainsi
//! `Partial`, à partir de sa 1re unité, jusqu'à la fin de l'indexation) ; la fin du fichier une fois l'indexation finie.
//! Elle est tenue pour toute piste connue, même sans unité ou muette depuis une rupture de PCR. (segment, instant) et position
//! ne reculent jamais et sont fusionnés séparément : un (segment, instant) figé n'empêche pas la
//! position d'avancer. Une indexation arrêtée fige l'horizon à sa dernière valeur.

use std::collections::{BTreeMap, VecDeque};

use ma_core::{
    AudioCodec, Family, Message, MessageSink, Param, Samples, Severity, TimeKind, TrackHorizon,
    TrackKind, TrackSegment, Unit, UnitKind,
};
use ma_es::{AudioFrame, AudioFramer, MAX_AUDIO_FRAME_BYTES, audio_framer, ticks_for_samples};
use ma_store::{EventKind, EventRow, MAX_BATCH_ROWS, MAX_EVENT_PAYLOAD, TrackRow};

use crate::epochs::{Epoch, Epochs};
use crate::events::EventTap;
use crate::index::SEGMENT_BACKSTEP;
use crate::messages::AUDIO_RESYNC;
use crate::pes::PesAssembler;
use crate::psi::{Section, SectionAssembler};
use crate::scan::ScannedPacket;
use crate::structure::TsStructure;
use crate::tables::{AudioKind, StreamKind};

/// Fenêtre autour d'un segment (2 s) : proximité d'un changement, marge de l'horizon.
pub const MARGIN_TICKS: i64 = 180_000;
/// Segments au plus par piste (fichier hostile : un recul de PTS à chaque unité).
pub const MAX_SEGMENTS_PER_TRACK: u32 = 4096;

const SUB_FAMILY: &str = "tracks";
const MASK_33: u64 = (1 << 33) - 1;
const PID_COUNT: usize = 8192;
/// Octets d'ES gardés derrière la fin du flux poussé : une trame rendue commence toujours dans
/// cette fenêtre (au plus une trame E-AC-3 fusionnée en attente et la suivante).
const AUDIO_WINDOW: u64 = 4 * MAX_AUDIO_FRAME_BYTES as u64;
/// Chunks, PES et trous gardés au plus par piste audio.
const MAX_AUDIO_MARKS: usize = 4096;
/// Débit TS maximal pris en compte (ASI, 270 Mbit/s), en octets par seconde.
const MAX_TS_BYTES_PER_S: u64 = 270_000_000 / 8;
/// Sans débit connu (aucun PCR), octets lus au-delà de la dernière trame placée d'une piste
/// audio pour la juger muette : 2 × `MARGIN_TICKS` (4 s) au débit maximal, pour qu'aucune piste
/// en retard de moins de 4 s ne soit jugée muette à tort.
pub(crate) const SILENT_BYTES: u64 = 4 * MAX_TS_BYTES_PER_S;

/// Signé de `a − b` modulo 2^33, ramené dans [−2^32, 2^32).
fn wrap_diff(a: u64, b: u64) -> i64 {
    let d = i64::try_from(a.wrapping_sub(b) & MASK_33).unwrap_or(0);
    if d >= 1 << 32 { d - (1 << 33) } else { d }
}

// ------------------------------------------------------------------ pistes

/// Nature d'une piste d'après la PMT.
fn track_kind(kind: StreamKind) -> TrackKind {
    match kind {
        StreamKind::Video(_) => TrackKind::VideoOther,
        StreamKind::Audio(a) => TrackKind::Audio(a.and_then(|a| match a {
            AudioKind::Aac => Some(AudioCodec::AacAdts),
            AudioKind::AacLatm => Some(AudioCodec::AacLatm),
            AudioKind::Ac3 => Some(AudioCodec::Ac3),
            AudioKind::Eac3 => Some(AudioCodec::Eac3),
            AudioKind::Mpeg => Some(AudioCodec::MpegAudio),
            AudioKind::Ac4 => None,
        })),
        StreamKind::Subtitles => TrackKind::Subtitles,
        StreamKind::Teletext => TrackKind::Teletext,
        StreamKind::Scte35 => TrackKind::Scte35,
        StreamKind::Data => TrackKind::Data,
    }
}

/// Unité que l'extraction des pistes découpe pour un flux de la PMT de nature `kind` (même règle
/// que les pistes, `unit_kind`) : `AudioFrame` pour un audio dont le codec est découpé en trames,
/// `Section` ou `Pes` sinon ; `None` : données, unité décidée au 1er PUSI. Un flux vidéo est
/// rendu `Pes` ici (piste « autre vidéo ») ; ses images relèvent de l'index, pas des pistes.
#[must_use]
pub fn stream_unit(kind: StreamKind, stream_type: u8) -> Option<UnitKind> {
    unit_kind(track_kind(kind), stream_type)
}

/// Unité d'une piste ; `None` : données, décidé au 1er PUSI.
fn unit_kind(kind: TrackKind, stream_type: u8) -> Option<UnitKind> {
    match kind {
        TrackKind::Audio(Some(_)) => Some(UnitKind::AudioFrame),
        TrackKind::Scte35 => Some(UnitKind::Section),
        TrackKind::Data if stream_type == 0x05 => Some(UnitKind::Section),
        TrackKind::Data => None,
        _ => Some(UnitKind::Pes),
    }
}

// ------------------------------------------------------------------ PCR

/// Débit d'un programme : ticks de 27 MHz par octet, en fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rate {
    ticks: u128,
    bytes: u128,
}

impl Rate {
    /// Durée (ticks de 90 kHz) de `bytes` octets.
    fn ticks90(self, bytes: u64) -> i64 {
        let t = u128::from(bytes) * self.ticks / self.bytes / 300;
        i64::try_from(t).unwrap_or(i64::MAX)
    }
}

/// Deux derniers PCR d'un PID de PCR et dernier débit valable.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PcrClock {
    prev: Option<(u64, i64)>,
    last: Option<(u64, i64)>,
    rate: Option<Rate>,
}

impl PcrClock {
    /// PCR vu ; `discontinuity` (`discontinuity_indicator`) : nouvelle base de temps, aucune
    /// interpolation ni débit à travers le saut.
    fn see(&mut self, offset: u64, pcr: i64, discontinuity: bool) {
        self.prev = if discontinuity { None } else { self.last };
        self.last = Some((offset, pcr));
        if let Some(((o0, c0), (o1, c1))) = self.prev.zip(self.last)
            && o1 > o0
            && c1 > c0
        {
            self.rate = Some(Rate {
                ticks: u128::from(c1.abs_diff(c0)),
                bytes: u128::from(o1 - o0),
            });
        }
    }

    /// Discontinuité déclarée : plus aucun instant d'arrivée avant le PCR suivant, qui repart
    /// seul (comme après un `discontinuity_indicator`) ; le débit connu reste.
    fn declare(&mut self) {
        self.prev = None;
        self.last = None;
    }

    /// Instant d'arrivée (33 bits, 90 kHz) de l'octet `offset`.
    fn arrival(&self, offset: u64) -> Option<u64> {
        let (o1, c1) = self.last?;
        let c = match self.prev {
            Some((o0, c0)) if o1 > o0 && c1 > c0 => {
                let d = (i128::from(offset) - i128::from(o1)) * i128::from(c1 - c0)
                    / i128::from(o1 - o0);
                i128::from(c1) + d
            }
            _ => i128::from(c1),
        };
        u64::try_from(c.div_euclid(300).rem_euclid(1 << 33)).ok()
    }
}

// ------------------------------------------------------------------ unités extraites

/// Unité extraite, avant son rang et sa résolution.
#[derive(Debug, Clone)]
struct Fresh {
    offset: u64,
    size: u64,
    kind: UnitKind,
    time_kind: TimeKind,
    pts33: Option<u64>,
    duration: Option<u32>,
    samples: Option<Samples>,
    damaged: bool,
    /// Charge utile gardée pour le relevé des événements (piste ID3 ou SCTE-35 seulement,
    /// [`MAX_EVENT_PAYLOAD`] octets au plus) ; `None` pour toute autre piste.
    payload: Option<Vec<u8>>,
}

/// Instant d'arrivée, ou aucun.
fn arrival(clock: Option<&PcrClock>, offset: u64) -> (Option<u64>, TimeKind) {
    match clock.and_then(|c| c.arrival(offset)) {
        Some(t) => (Some(t), TimeKind::Arrival),
        None => (None, TimeKind::None),
    }
}

/// Début de PES d'une piste audio.
#[derive(Debug, Clone, Copy)]
struct PesMark {
    es_start: u64,
    pts: Option<u64>,
    taken: bool,
}

/// Octets d'ES d'un paquet.
#[derive(Debug, Clone, Copy)]
struct Chunk {
    end: u64,
    offset: u64,
}

/// PTS de la dernière trame horodatée et échantillons écoulés depuis.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    pts: u64,
    samples: u64,
    rate: u32,
}

/// Trames d'une piste audio reconnue.
struct AudioUnits {
    asm: PesAssembler,
    framer: Box<dyn AudioFramer>,
    es_total: u64,
    pes: VecDeque<PesMark>,
    gaps: VecDeque<u64>,
    chunks: VecDeque<Chunk>,
    anchor: Option<Anchor>,
    /// Début de la dernière trame traitée.
    prev_start: Option<u64>,
    /// Fin de la dernière trame rendue : les suivantes commencent au-delà.
    floor: u64,
    frames: Vec<AudioFrame>,
}

impl AudioUnits {
    fn new(pid: u16, codec: AudioCodec) -> Self {
        AudioUnits {
            asm: PesAssembler::new(pid),
            framer: audio_framer(codec),
            es_total: 0,
            pes: VecDeque::new(),
            gaps: VecDeque::new(),
            chunks: VecDeque::new(),
            anchor: None,
            prev_start: None,
            floor: 0,
            frames: Vec::new(),
        }
    }

    fn push(&mut self, pkt: &ScannedPacket<'_>, sink: &mut dyn MessageSink, out: &mut Vec<Fresh>) {
        let pid = pkt.packet.header.pid;
        let Some(c) = self.asm.push(pkt, sink) else {
            return;
        };
        if c.gap_before {
            self.framer.gap();
            if self.gaps.back() != Some(&self.es_total) {
                self.gaps.push_back(self.es_total);
            }
        }
        if let Some(s) = c.pes_start {
            let mark = PesMark {
                es_start: self.es_total,
                pts: s.pts,
                taken: false,
            };
            match self.pes.back_mut() {
                // PES précédent sans aucun octet d'ES : remplacé.
                Some(last) if last.es_start == self.es_total => *last = mark,
                _ => self.pes.push_back(mark),
            }
        }
        if !c.data.is_empty() {
            let len = c.data.len() as u64;
            self.chunks.push_back(Chunk {
                end: self.es_total + len,
                offset: pkt.offset,
            });
            self.framer.push(c.data, &mut self.frames);
            self.es_total += len;
        }
        self.drain(out);
        self.report(pid, pkt.offset, sink);
        self.prune();
    }

    fn finish(&mut self, pid: u16, at: u64, sink: &mut dyn MessageSink, out: &mut Vec<Fresh>) {
        self.framer.finish(&mut self.frames);
        self.drain(out);
        self.report(pid, at, sink);
    }

    /// `ts-audio-resync` pour les octets ignorés par le découpeur.
    fn report(&mut self, pid: u16, at: u64, sink: &mut dyn MessageSink) {
        let skipped = self.framer.take_skipped();
        if skipped > 0 {
            sink.push(
                Message::new(
                    &AUDIO_RESYNC,
                    Severity::Warning,
                    Family::Transport,
                    SUB_FAMILY,
                )
                .param("pid", Param::Pid(pid))
                .param("skipped", Param::UInt(skipped))
                .at(at)
                .pid(pid),
            );
        }
    }

    /// Offset du paquet qui porte l'octet d'ES `at` (le plus ancien connu à défaut).
    fn offset_of(&self, at: u64) -> u64 {
        let i = self.chunks.partition_point(|c| c.end <= at);
        self.chunks
            .get(i)
            .or(self.chunks.front())
            .map_or(0, |c| c.offset)
    }

    fn gap_in(&self, from: u64, to: u64) -> bool {
        self.gaps.iter().any(|&g| g > from && g <= to)
    }

    fn drain(&mut self, out: &mut Vec<Fresh>) {
        let frames = std::mem::take(&mut self.frames);
        for f in &frames {
            out.push(self.time(f));
            self.floor = self.floor.max(f.end);
        }
        self.frames = frames;
        self.frames.clear();
    }

    /// Horodatage d'une trame (voir le module).
    fn time(&mut self, f: &AudioFrame) -> Fresh {
        // Octets perdus depuis la trame précédente : la somme des durées ne vaut plus.
        if self.gap_in(self.prev_start.unwrap_or(0), f.start) {
            self.anchor = None;
        }
        let i = self.pes.partition_point(|p| p.es_start <= f.start);
        let fresh = i.checked_sub(1).and_then(|i| {
            let p = self.pes[i];
            (!p.taken && !self.gap_in(p.es_start, f.start))
                .then_some(p.pts)
                .flatten()
                .map(|pts| (i, pts))
        });
        let (pts33, time_kind) = if let Some((i, pts)) = fresh {
            self.pes[i].taken = true;
            self.anchor = Some(Anchor {
                pts,
                samples: 0,
                rate: f.sample_rate,
            });
            (Some(pts & MASK_33), TimeKind::Pts)
        } else {
            match self.anchor {
                Some(a) if a.rate == f.sample_rate && a.rate > 0 => {
                    match ticks_for_samples(a.samples, a.rate) {
                        Some(t) => (Some(a.pts.wrapping_add(t) & MASK_33), TimeKind::Derived),
                        None => (None, TimeKind::None),
                    }
                }
                _ => {
                    self.anchor = None;
                    (None, TimeKind::None)
                }
            }
        };
        let n = self.anchor.map_or(0, |a| a.samples);
        let samples = u64::from(f.samples);
        let duration = ticks_for_samples(n + samples, f.sample_rate)
            .zip(ticks_for_samples(n, f.sample_rate))
            .and_then(|(b, a)| u32::try_from(b - a).ok());
        if let Some(a) = self.anchor.as_mut() {
            a.samples += samples;
        }
        if f.damaged {
            self.anchor = None;
        }
        self.prev_start = Some(f.start);
        Fresh {
            offset: self.offset_of(f.start),
            size: f.end - f.start,
            kind: UnitKind::AudioFrame,
            time_kind,
            pts33,
            duration,
            samples: (f.sample_rate > 0 && f.samples > 0).then_some(Samples {
                count: f.samples,
                rate: f.sample_rate,
            }),
            damaged: f.damaged,
            payload: None,
        }
    }

    /// Oublie ce qu'aucune trame à venir ne peut référencer (bornes en nombre sur flux hostile).
    fn prune(&mut self) {
        let old = |end: u64| self.es_total - end > AUDIO_WINDOW;
        while self
            .chunks
            .front()
            .is_some_and(|c| c.end <= self.floor || old(c.end))
            || self.chunks.len() > MAX_AUDIO_MARKS
        {
            self.chunks.pop_front();
        }
        while self.pes.len() > MAX_AUDIO_MARKS
            || self
                .pes
                .get(1)
                .is_some_and(|p| p.es_start <= self.floor || old(p.es_start))
        {
            self.pes.pop_front();
        }
        let low = self
            .pes
            .front()
            .map_or(self.es_total, |p| p.es_start)
            .min(self.prev_start.unwrap_or(self.es_total));
        while self.gaps.len() > MAX_AUDIO_MARKS || self.gaps.front().is_some_and(|&g| g < low) {
            self.gaps.pop_front();
        }
    }
}

/// PES en cours d'une piste à unités PES.
#[derive(Debug, Clone)]
struct OpenPes {
    unit: Fresh,
}

/// Piste dont l'unité est le PES.
struct PesUnits {
    asm: PesAssembler,
    open: Option<OpenPes>,
    /// Garder la charge utile de chaque PES (piste d'événements ID3).
    capture: bool,
}

impl PesUnits {
    fn new(pid: u16, capture: bool) -> Self {
        PesUnits {
            asm: PesAssembler::new(pid),
            open: None,
            capture,
        }
    }
}

/// Ajoute `data` à la charge gardée `buf`, sans dépasser [`MAX_EVENT_PAYLOAD`] octets.
fn keep(buf: &mut Vec<u8>, data: &[u8]) {
    let room = MAX_EVENT_PAYLOAD.saturating_sub(buf.len());
    buf.extend_from_slice(&data[..data.len().min(room)]);
}

impl PesUnits {
    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        let Some(c) = self.asm.push(pkt, sink) else {
            return;
        };
        if let Some(s) = c.pes_start {
            // Octets perdus avant ce début : la fin du PES précédent.
            if let Some(o) = self.open.as_mut() {
                o.unit.damaged |= c.gap_before;
            }
            self.close(out);
            let (pts33, time_kind) = match s.pts {
                Some(p) => (Some(p & MASK_33), TimeKind::Pts),
                None => arrival(clock, s.packet_offset),
            };
            self.open = Some(OpenPes {
                unit: Fresh {
                    offset: s.packet_offset,
                    size: 0,
                    kind: UnitKind::Pes,
                    time_kind,
                    pts33,
                    duration: None,
                    samples: None,
                    damaged: false,
                    payload: self.capture.then(Vec::new),
                },
            });
        } else if let Some(o) = self.open.as_mut() {
            o.unit.damaged |= c.gap_before;
        }
        if let Some(o) = self.open.as_mut() {
            o.unit.size += c.data.len() as u64;
            if let Some(buf) = o.unit.payload.as_mut() {
                keep(buf, c.data);
            }
        }
    }

    fn close(&mut self, out: &mut Vec<Fresh>) {
        if let Some(o) = self.open.take() {
            out.push(o.unit);
        }
    }
}

/// Piste dont l'unité est la section.
struct SectionUnits {
    asm: SectionAssembler,
    done: Vec<Section>,
    /// Section en cours d'assemblage (selon l'assembleur, seule source de vérité) : offset de son
    /// paquet de début et arrivée calculée à la lecture de ce paquet (son époque, donc son
    /// segment, suit de son offset). Elle
    /// borne l'horizon tant qu'elle s'assemble (comme un PES ouvert) ; oubliée quand l'assembleur
    /// l'émet ou l'abandonne.
    pending: Option<SectionStart>,
    /// Garder chaque section entière (piste d'événements SCTE-35).
    capture: bool,
}

/// Début d'une section : paquet à PUSI où elle commence, instant d'arrivée calculé à la lecture
/// de ce paquet (une section sur plusieurs paquets est datée par les deux derniers PCR avant son
/// début, jamais par l'horloge de son émission) ; son segment est celui de ce paquet.
#[derive(Debug, Clone, Copy)]
struct SectionStart {
    offset: u64,
    time: (Option<u64>, TimeKind),
}

impl SectionUnits {
    fn new(pid: u16, capture: bool) -> Self {
        SectionUnits {
            asm: SectionAssembler::new(pid),
            done: Vec::new(),
            pending: None,
            capture,
        }
    }

    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        // Paquets de la piste seulement (`Units` aiguille par PID). Seul un paquet à PUSI peut
        // faire commencer une section : son arrivée est calculée maintenant, à sa lecture.
        let here = pkt.packet.header.pusi.then(|| SectionStart {
            offset: pkt.offset,
            time: arrival(clock, pkt.offset),
        });
        let before = self.pending.take();
        let start_at = |offset: u64| {
            [before, here]
                .into_iter()
                .flatten()
                .find(|s| s.offset == offset)
        };
        self.asm.push(pkt, &mut self.done, sink);
        for s in self.done.drain(..) {
            // Début inconnu (impossible sans PUSI lu) : sans instant, jamais l'horloge du moment.
            let (pts33, time_kind) = start_at(s.offset).map_or((None, TimeKind::None), |f| f.time);
            // Section gardée telle qu'assemblée : ses 3 octets d'en-tête et son corps (une section
            // longue perd son en-tête étendu et son CRC ; SCTE-35 est une section courte, entière).
            let payload = self.capture.then(|| {
                let mut buf =
                    Vec::with_capacity((s.head.len() + s.body.len()).min(MAX_EVENT_PAYLOAD));
                keep(&mut buf, &s.head);
                keep(&mut buf, &s.body);
                buf
            });
            out.push(Fresh {
                offset: s.offset,
                size: s.len as u64,
                kind: UnitKind::Section,
                time_kind,
                pts33,
                duration: None,
                samples: None,
                damaged: !s.crc_ok,
                payload,
            });
        }
        // Section encore en cours après ce paquet (commencée avant ou dans ce paquet) ; une
        // section abandonnée par l'assembleur (paquet perdu, données invalides) est oubliée.
        self.pending = self.asm.pending_start().map(|o| {
            start_at(o).unwrap_or(SectionStart {
                offset: o,
                time: (None, TimeKind::None),
            })
        });
    }
}

enum Extractor {
    Audio(Box<AudioUnits>),
    Pes(PesUnits),
    Section(SectionUnits),
    /// Données : PES ou sections, décidé au 1er PUSI.
    Undecided,
}

/// PID d'une piste de ce TS. Les pistes d'un TS sont désignées par leur PID (13 bits) : la
/// conversion de leur identifiant de piste (`u32`, pour le `track_ID` d'un MP4) ne peut pas
/// échouer.
pub(crate) fn ts_pid(track: u32) -> u16 {
    u16::try_from(track).expect("piste d'un TS : son identifiant est un PID sur 13 bits")
}

/// Extraction d'une piste en cours.
struct TrackState {
    pid: u16,
    program: u16,
    ex: Extractor,
    /// Piste d'événements (ID3, SCTE-35) : charge utile de ses unités gardée.
    capture: bool,
}

impl TrackState {
    fn new(row: &TrackRow, decided: bool, capture: bool) -> Self {
        let ex = match (row.kind, row.unit) {
            (TrackKind::Audio(Some(codec)), UnitKind::AudioFrame) => {
                Extractor::Audio(Box::new(AudioUnits::new(ts_pid(row.pid), codec)))
            }
            (_, UnitKind::Section) => {
                Extractor::Section(SectionUnits::new(ts_pid(row.pid), capture))
            }
            _ if !decided => Extractor::Undecided,
            _ => Extractor::Pes(PesUnits::new(ts_pid(row.pid), capture)),
        };
        TrackState {
            pid: ts_pid(row.pid),
            program: row.program,
            ex,
            capture,
        }
    }

    /// Décide l'unité d'une piste de données sur son 1er PUSI lisible.
    fn decide(&mut self, pkt: &ScannedPacket<'_>) -> Option<UnitKind> {
        let h = &pkt.packet.header;
        let payload = pkt.packet.payload;
        if !matches!(self.ex, Extractor::Undecided)
            || !h.pusi
            || h.tei
            || h.scrambling != 0
            || payload.is_empty()
        {
            return None;
        }
        if payload.starts_with(&[0, 0, 1]) {
            self.ex = Extractor::Pes(PesUnits::new(self.pid, self.capture));
            Some(UnitKind::Pes)
        } else {
            self.ex = Extractor::Section(SectionUnits::new(self.pid, self.capture));
            Some(UnitKind::Section)
        }
    }

    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        match &mut self.ex {
            Extractor::Audio(a) => a.push(pkt, sink, out),
            Extractor::Pes(p) => p.push(pkt, clock, sink, out),
            Extractor::Section(s) => s.push(pkt, clock, sink, out),
            Extractor::Undecided => {}
        }
    }

    fn finish(&mut self, at: u64, sink: &mut dyn MessageSink, out: &mut Vec<Fresh>) {
        match &mut self.ex {
            Extractor::Audio(a) => a.finish(self.pid, at, sink, out),
            Extractor::Pes(p) => p.close(out),
            Extractor::Section(_) | Extractor::Undecided => {}
        }
    }

    /// Jonction déclarée devant `pkt` (voir `PesAssembler::junction`).
    fn junction(&mut self, pkt: &ScannedPacket<'_>, lost: bool, sink: &mut dyn MessageSink) {
        match &mut self.ex {
            Extractor::Audio(a) => a.asm.junction(pkt, lost, sink),
            Extractor::Pes(p) => p.asm.junction(pkt, lost, sink),
            Extractor::Section(_) | Extractor::Undecided => {}
        }
    }

    /// Offset du paquet de début de la plus ancienne unité commencée mais pas encore rendue
    /// (PES ouvert, section en cours d'assemblage, trame audio dont des octets sont reçus).
    fn open_offset(&self) -> Option<u64> {
        match &self.ex {
            Extractor::Pes(PesUnits { open: Some(o), .. }) => Some(o.unit.offset),
            Extractor::Section(s) => s.pending.map(|f| f.offset),
            Extractor::Audio(a) => (a.es_total > a.floor).then(|| a.offset_of(a.floor)),
            _ => None,
        }
    }

    /// Unité commencée mais pas encore rendue (PES ouvert, section en cours d'assemblage : la
    /// plus ancienne), pour l'horizon : son instant brut.
    fn open(&self) -> Option<u64> {
        match &self.ex {
            Extractor::Pes(PesUnits { open: Some(o), .. }) => o.unit.pts33,
            Extractor::Section(s) => s.pending.and_then(|f| f.time.0),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ segments de piste

/// Segment d'une piste en cours (voir le module).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiveSeg {
    seg: u32,
    /// Époque PCR du programme où commence sa 1re unité (ou celle où il a été reporté, voir
    /// [`TrackSegs::place`]).
    epoch: u32,
    /// Ouvert par un recul de PTS (pas par une nouvelle époque).
    by_backstep: bool,
    first_offset: u64,
    /// Ancre : (PTS brut, instant) de sa 1re unité horodatée ; `None` : aucune encore.
    anchor: Option<(u64, i64)>,
    /// Dernière unité horodatée (PTS brut, instant) : base du déroulement.
    last: (u64, i64),
    lo: i64,
    hi: i64,
}

/// Segments d'une piste : le dernier envoyé (sa fin peut encore changer), puis ceux qui ne
/// l'ont pas été ; le dernier est le segment courant.
#[derive(Debug, Default)]
struct TrackSegs {
    live: Vec<LiveSeg>,
    /// Fin la plus tardive (instant + durée, au moins 1 tick) des unités horodatées de la
    /// piste : ancre du prochain segment.
    end: Option<i64>,
    /// Dernière valeur envoyée du segment en tête de `live`.
    sent: Option<TrackSegment>,
}

impl TrackSegs {
    /// Place l'unité `unit` qui commence dans l'époque `epoch` (époques du programme :
    /// `epochs`) : `(time, segment)`.
    ///
    /// Nouvelle base vue par la piste avant le 1er PCR de sa nouvelle époque (paquets audio
    /// multiplexés en avance) : le recul de PTS ouvre le segment dans l'ancienne époque ; quand
    /// la nouvelle époque arrive, ce segment courant, ouvert par un recul après le dernier PCR de
    /// son époque, y est reporté au lieu d'en ouvrir un autre (une rupture, un segment).
    fn place(&mut self, unit: &Fresh, epoch: u32, epochs: &[Epoch]) -> (Option<i64>, u32) {
        let open = match self.live.last_mut() {
            None => true,
            Some(cur) if cur.seg + 1 >= MAX_SEGMENTS_PER_TRACK => false,
            Some(cur) if epoch > cur.epoch => {
                let last_pcr = epochs
                    .get(usize::try_from(cur.epoch).unwrap_or(usize::MAX))
                    .and_then(|e| e.last_pcr_offset);
                if cur.by_backstep
                    && last_pcr.is_some_and(|o| cur.first_offset > o)
                    && !declared_between(epochs, cur.epoch, epoch)
                {
                    cur.epoch = epoch;
                    false
                } else {
                    true
                }
            }
            Some(cur) => Self::backstep(cur, unit),
        };
        if open {
            let (seg, by_backstep) = self
                .live
                .last()
                .map_or((0, false), |cur| (cur.seg + 1, epoch == cur.epoch));
            self.live.push(LiveSeg {
                seg,
                epoch,
                by_backstep,
                first_offset: unit.offset,
                anchor: None,
                last: (0, 0),
                lo: 0,
                hi: 0,
            });
        }
        let end = &mut self.end;
        let Some(cur) = self.live.last_mut() else {
            return (None, 0);
        };
        let Some(pts) = unit.pts33 else {
            return (None, cur.seg);
        };
        let time = if cur.anchor.is_some() {
            cur.last.1.saturating_add(wrap_diff(pts, cur.last.0))
        } else {
            // 1re unité horodatée du segment : son ancre.
            let at = end.unwrap_or_else(|| i64::try_from(pts).unwrap_or(0));
            cur.anchor = Some((pts, at));
            (cur.lo, cur.hi) = (at, at);
            at
        };
        cur.last = (pts, time);
        cur.lo = cur.lo.min(time);
        cur.hi = cur.hi.max(time);
        let unit_end = time.saturating_add(i64::from(unit.duration.unwrap_or(0).max(1)));
        *end = Some(end.map_or(unit_end, |x| x.max(unit_end)));
        (Some(time), cur.seg)
    }

    /// Piste à instants PTS dont l'unité recule de plus de `SEGMENT_BACKSTEP` sous `hi`.
    fn backstep(c: &LiveSeg, f: &Fresh) -> bool {
        let (Some(p), Some(_)) = (f.pts33, c.anchor) else {
            return false;
        };
        matches!(f.time_kind, TimeKind::Pts | TimeKind::Derived)
            && c.last.1.saturating_add(wrap_diff(p, c.last.0))
                < c.hi.saturating_sub(SEGMENT_BACKSTEP)
    }

    /// Segments ancrés à envoyer (ceux qui ont changé), bornes en position comprises ; ne garde
    /// ensuite que le segment courant.
    fn take(&mut self, pid: u16, epochs: &[Epoch]) -> Vec<TrackSegment> {
        let mut out = Vec::new();
        for (i, s) in self.live.iter().enumerate() {
            let Some((raw, anchor)) = s.anchor else {
                continue;
            };
            let next = self.live.get(i + 1).map(|n| n.first_offset);
            let capped = s.seg + 1 >= MAX_SEGMENTS_PER_TRACK;
            let epoch = epochs.get(usize::try_from(s.epoch).unwrap_or(usize::MAX));
            // Segment courant ouvert par un recul après le dernier PCR de son époque : il sera
            // reporté dans la nouvelle époque à sa prochaine unité (`place`), et l'horizon le
            // traite déjà ainsi (`unread`) ; la fin de l'ancienne époque ne le borne pas.
            let carried = i + 1 == self.live.len()
                && !capped
                && s.by_backstep
                && epoch
                    .and_then(|e| e.last_pcr_offset)
                    .is_some_and(|o| s.first_offset > o)
                && !declared_between(epochs, s.epoch, s.epoch.saturating_add(1));
            let epoch_end = epoch
                .and_then(|e| e.end_offset)
                .filter(|_| !capped && !carried);
            let end_offset = match (next, epoch_end) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let row = TrackSegment {
                pid: u32::from(pid),
                seg: s.seg,
                anchor_raw33: raw,
                anchor,
                lo: s.lo,
                hi: s.hi,
                first_offset: s.first_offset,
                end_offset,
            };
            if i > 0 || self.sent != Some(row) {
                out.push(row);
            }
        }
        if let Some(last) = self.live.len().checked_sub(1) {
            self.live.drain(..last);
            if out.last().is_some_and(|r| r.seg == self.live[0].seg) {
                self.sent = out.last().copied();
            }
        }
        out
    }
}

/// Une époque de `(from, to]` a été ouverte par une discontinuité déclarée : un segment ouvert
/// avant elle n'y est jamais reporté (la jonction sépare les bases, quel que soit le sens du
/// saut de PTS).
fn declared_between(epochs: &[Epoch], from: u32, to: u32) -> bool {
    let first = usize::try_from(from)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let last = usize::try_from(to).unwrap_or(usize::MAX);
    epochs
        .get(first..=last.min(epochs.len().saturating_sub(1)))
        .is_some_and(|eps| eps.iter().any(|e| e.declared))
}

/// Rang de l'époque du programme qui contient `offset` (0 avant le 1er PCR).
fn epoch_of(epochs: &[Epoch], offset: u64) -> u32 {
    match epochs.last() {
        None => 0,
        Some(l) if offset >= l.first_offset => l.n,
        Some(_) => {
            let i = epochs.partition_point(|e| e.first_offset <= offset);
            epochs.get(i.saturating_sub(1)).map_or(0, |e| e.n)
        }
    }
}

// ------------------------------------------------------------------ toutes les pistes

/// Unités d'un programme.
#[derive(Debug, Default)]
struct ProgramUnits {
    pcr_pid: Option<u16>,
    /// Unités extraites, à envoyer.
    ready: Vec<Unit>,
}

/// Piste connue (une fois par PID) : ligne, rang de la prochaine unité, segments, horizon.
struct TrackInfo {
    row: TrackRow,
    next: u64,
    segs: TrackSegs,
    /// Piste audio : sa dernière trame (borne de l'horizon).
    tail: Option<Tail>,
    /// Dernier horizon envoyé.
    horizon: Option<TrackHorizon>,
    /// Genre des événements que portent ses unités (piste ID3 ou SCTE-35).
    event: Option<EventKind>,
}

/// Borne (segment, instant) d'un horizon de piste, ordonnée par segment puis instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Bound {
    seg: u32,
    time: i64,
}

/// Dernière trame d'une piste audio : fin (segment, instant + durée) de la plus tardive trame
/// horodatée, et offset de la dernière trame placée.
#[derive(Debug, Clone, Copy)]
struct Tail {
    end: Option<Bound>,
    offset: u64,
}

impl TrackSegs {
    /// Instant brut `pts33` ramené dans le segment courant (voir le module) ; segment pas encore
    /// ancré : sa future ancre moins `MARGIN_TICKS` (`i64::MIN` si la piste n'a encore aucun
    /// instant).
    fn at(&self, pts33: u64) -> Option<Bound> {
        let cur = self.live.last()?;
        let time = match cur.anchor {
            Some(_) => cur.last.1.saturating_add(wrap_diff(pts33, cur.last.0)),
            None => self
                .end
                .map_or(i64::MIN, |e| e.saturating_sub(MARGIN_TICKS)),
        };
        Some(Bound { seg: cur.seg, time })
    }

    /// `hi` du segment courant moins `MARGIN_TICKS` (pas encore ancré : comme [`Self::at`]).
    fn below_hi(&self) -> Option<Bound> {
        let cur = self.live.last()?;
        match cur.anchor {
            Some(_) => Some(Bound {
                seg: cur.seg,
                time: cur.hi.saturating_sub(MARGIN_TICKS),
            }),
            None => self.at(0),
        }
    }

    /// Borne des unités pas encore lues : dernier PCR (`pcr`, 27 MHz, à l'offset `pcr_offset`)
    /// ; `None` : aucun PCR (voir le module).
    fn unread(&self, pcr: Option<(u64, i64)>, epochs: &[Epoch]) -> Option<Bound> {
        let cur = self.live.last()?;
        let Some((offset, value)) = pcr else {
            return self.below_hi();
        };
        let pcr33 = u64::try_from(value.div_euclid(300).rem_euclid(1 << 33)).ok()?;
        let epoch = epoch_of(epochs, offset);
        let opened_in = epoch_of(epochs, cur.first_offset);
        if epoch <= cur.epoch {
            // Ouvert par un recul dans cette époque, pas reporté : base pas encore celle du PCR.
            if cur.by_backstep && opened_in >= cur.epoch {
                return self.below_hi();
            }
            return self.at(pcr33);
        }
        if cur.seg + 1 >= MAX_SEGMENTS_PER_TRACK {
            return Some(Bound {
                seg: cur.seg,
                time: i64::MIN,
            });
        }
        let last_pcr = epochs
            .get(usize::try_from(cur.epoch).unwrap_or(usize::MAX))
            .and_then(|e| e.last_pcr_offset);
        if cur.by_backstep
            && last_pcr.is_some_and(|o| cur.first_offset > o)
            && !declared_between(epochs, cur.epoch, epoch)
        {
            // Reporté dans la nouvelle époque à sa prochaine unité : même base que le PCR.
            return self.at(pcr33);
        }
        Some(Bound {
            seg: cur.seg + 1,
            time: i64::MIN,
        })
    }
}

/// Fin de la trame audio horodatée `u` dans la piste.
fn note_tail(tail: Option<&mut Tail>, u: &Unit) {
    if let (UnitKind::AudioFrame, Some(t), Some(seg), Some(tail)) = (u.kind, u.time, u.seg, tail) {
        let end = Bound {
            seg,
            time: t.saturating_add(i64::from(u.duration.unwrap_or(0))),
        };
        tail.end = tail.end.max(Some(end));
    }
}

/// Unités de toutes les pistes du fichier.
pub(crate) struct Units {
    /// PID → 1 + position dans `states` ; 0 : pas une piste suivie.
    slot: Vec<u16>,
    states: Vec<Option<TrackState>>,
    /// Pistes connues (une fois par PID).
    rows: BTreeMap<u16, TrackInfo>,
    programs: BTreeMap<u16, ProgramUnits>,
    clocks: BTreeMap<u16, PcrClock>,
    fresh: Vec<Fresh>,
    /// Relevé des événements (unités des pistes ID3 et SCTE-35).
    events: EventTap,
    /// Un lot prêt est plein.
    dirty: bool,
    /// Dernier offset de paquet vu.
    at: u64,
}

impl Units {
    pub(crate) fn new() -> Self {
        Units {
            slot: vec![0; PID_COUNT],
            states: Vec::new(),
            rows: BTreeMap::new(),
            programs: BTreeMap::new(),
            clocks: BTreeMap::new(),
            fresh: Vec::new(),
            events: EventTap::default(),
            dirty: false,
            at: 0,
        }
    }

    /// PCR vu sur `pid` (27 MHz, déroulé).
    pub(crate) fn see_pcr(&mut self, pid: u16, offset: u64, pcr: i64, discontinuity: bool) {
        self.clocks
            .entry(pid)
            .or_default()
            .see(offset, pcr, discontinuity);
    }

    /// Discontinuité déclarée : la paire de PCR de chaque PID de PCR repart du PCR suivant
    /// (aucune interpolation à travers la jonction). Chaque piste ouvre son segment à sa 1re
    /// unité de la nouvelle époque (`Epochs::declare`).
    pub(crate) fn declare(&mut self) {
        for c in self.clocks.values_mut() {
            c.declare();
        }
    }

    /// Programmes connus.
    pub(crate) fn programs(&self) -> Vec<u16> {
        self.programs.keys().copied().collect()
    }

    /// Débit du programme (PCR).
    fn rate(&self, program: u16) -> Option<Rate> {
        let pcr = self.programs.get(&program)?.pcr_pid?;
        self.clocks.get(&pcr)?.rate
    }

    /// Suit une nouvelle structure. `is_video` : PID indexé comme vidéo. Rend les pistes
    /// nouvelles (une fois par PID).
    pub(crate) fn follow(
        &mut self,
        structure: &TsStructure,
        is_video: &dyn Fn(u16) -> bool,
        epochs: &Epochs,
        sink: &mut dyn MessageSink,
    ) -> Vec<TrackRow> {
        for prog in &structure.programs {
            let p = self.programs.entry(prog.number).or_default();
            p.pcr_pid = prog.pcr_pid;
        }
        let mut wanted: Vec<(u16, u16, u8, StreamKind, bool)> = Vec::new();
        for prog in &structure.programs {
            for es in &prog.streams {
                if !es.analysed && !is_video(es.pid) && wanted.iter().all(|w| w.0 != es.pid) {
                    wanted.push((es.pid, prog.number, es.stream_type, es.kind, es.id3));
                }
            }
        }
        // Pistes retirées : fin de leur extraction.
        for i in 0..self.states.len() {
            let gone = self.states[i]
                .as_ref()
                .is_some_and(|s| wanted.iter().all(|w| w.0 != s.pid));
            if gone && let Some(mut s) = self.states[i].take() {
                self.slot[usize::from(s.pid)] = 0;
                let mut fresh = std::mem::take(&mut self.fresh);
                s.finish(self.at, sink, &mut fresh);
                self.emit(s.pid, s.program, &mut fresh, epochs, sink);
                self.fresh = fresh;
            }
        }
        let mut new_rows = Vec::new();
        for (pid, program, stream_type, kind, id3) in wanted {
            let Some(slot) = self.slot.get_mut(usize::from(pid)) else {
                continue;
            };
            if *slot != 0 {
                continue;
            }
            // PID qui revient : sa piste d'origine (programme, nature, rangs, segments) continue.
            let (row, decided, event) = if let Some(info) = self.rows.get(&pid) {
                (info.row.clone(), true, info.event)
            } else {
                let kind = track_kind(kind);
                let unit = unit_kind(kind, stream_type);
                let row = TrackRow {
                    pid: u32::from(pid),
                    program,
                    stream_type,
                    kind,
                    unit: unit.unwrap_or(UnitKind::Pes),
                };
                // Pistes d'événements : SCTE-35, et données ID3 (PMT, `EsInfo::id3`).
                let event = match kind {
                    TrackKind::Scte35 => Some(EventKind::Scte35Section),
                    TrackKind::Data if id3 => Some(EventKind::Id3),
                    _ => None,
                };
                self.rows.insert(
                    pid,
                    TrackInfo {
                        row: row.clone(),
                        next: 0,
                        segs: TrackSegs::default(),
                        tail: None,
                        horizon: None,
                        event,
                    },
                );
                new_rows.push(row.clone());
                (row, unit.is_some(), event)
            };
            // Place libérée par une piste retirée (PMT qui change souvent : `states` borné par
            // le nombre de PID suivis à la fois).
            let state = Some(TrackState::new(&row, decided, event.is_some()));
            let at = if let Some(free) = self.states.iter().position(Option::is_none) {
                self.states[free] = state;
                free
            } else {
                self.states.push(state);
                self.states.len() - 1
            };
            *slot = u16::try_from(at + 1).unwrap_or(0);
        }
        new_rows
    }

    /// Piste suivie du PID `pid` : (position, programme).
    pub(crate) fn track_of(&self, pid: u16) -> Option<(usize, u16)> {
        let i = usize::from(*self.slot.get(usize::from(pid))?).checked_sub(1)?;
        Some((i, self.states.get(i)?.as_ref()?.program))
    }

    /// Jonction déclarée devant `pkt`, 1er paquet de la piste `i` qui la suit (voir
    /// `PesAssembler::junction`). Les sections suivent `discontinuity_indicator`.
    pub(crate) fn junction(
        &mut self,
        i: usize,
        pkt: &ScannedPacket<'_>,
        lost: bool,
        sink: &mut dyn MessageSink,
    ) {
        if let Some(state) = self.states.get_mut(i).and_then(Option::as_mut) {
            state.junction(pkt, lost, sink);
        }
    }

    /// Paquet de la piste `i` ; `epochs` : époques PCR vues jusqu'à ce paquet. Rend la piste
    /// mise à jour quand l'unité d'une piste de données vient d'être décidée.
    pub(crate) fn push(
        &mut self,
        i: usize,
        pkt: &ScannedPacket<'_>,
        epochs: &Epochs,
        sink: &mut dyn MessageSink,
    ) -> Option<TrackRow> {
        self.at = pkt.offset;
        let state = self.states.get_mut(i).and_then(Option::as_mut)?;
        let decided = state.decide(pkt);
        let clock = self
            .programs
            .get(&state.program)
            .and_then(|p| p.pcr_pid)
            .and_then(|pcr| self.clocks.get(&pcr));
        let mut fresh = std::mem::take(&mut self.fresh);
        state.push(pkt, clock, sink, &mut fresh);
        let (pid, program) = (state.pid, state.program);
        self.emit(pid, program, &mut fresh, epochs, sink);
        self.fresh = fresh;
        let unit = decided?;
        let info = self.rows.get_mut(&pid)?;
        info.row.unit = unit;
        Some(info.row.clone())
    }

    /// Fin du flux : dernières trames et PES de chaque piste.
    pub(crate) fn finish(&mut self, epochs: &Epochs, sink: &mut dyn MessageSink) {
        for i in 0..self.states.len() {
            let Some(mut s) = self.states[i].take() else {
                continue;
            };
            let mut fresh = std::mem::take(&mut self.fresh);
            s.finish(self.at, sink, &mut fresh);
            self.emit(s.pid, s.program, &mut fresh, epochs, sink);
            self.fresh = fresh;
            self.states[i] = Some(s);
        }
    }

    /// Range les unités extraites : rang, segment et instant dans le repère de la piste (voir
    /// le module), prêtes à envoyer.
    fn emit(
        &mut self,
        pid: u16,
        program: u16,
        fresh: &mut Vec<Fresh>,
        epochs: &Epochs,
        sink: &mut dyn MessageSink,
    ) {
        if fresh.is_empty() {
            return;
        }
        let Some(info) = self.rows.get_mut(&pid) else {
            fresh.clear();
            return;
        };
        let eps = epochs.of_program(program);
        let p = self.programs.entry(program).or_default();
        for mut f in fresh.drain(..) {
            let payload = f.payload.take();
            if f.kind == UnitKind::AudioFrame {
                let tail = info.tail.get_or_insert(Tail {
                    end: None,
                    offset: f.offset,
                });
                // Seule une trame placée prouve que la piste avance : une piste qui ne produit
                // plus que des trames non placées finit jugée muette.
                if f.pts33.is_some() {
                    tail.offset = f.offset;
                }
            }
            let (time, seg) = info.segs.place(&f, epoch_of(eps, f.offset), eps);
            let unit = Unit {
                pid: u32::from(pid),
                seq: info.next,
                offset: f.offset,
                size: u32::try_from(f.size).unwrap_or(u32::MAX),
                kind: f.kind,
                time_kind: f.time_kind,
                pts33: f.pts33,
                raw_time: None,
                duration: f.duration,
                samples: f.samples,
                time,
                seg: time.map(|_| seg),
                seg_hint: seg,
                damaged: f.damaged,
            };
            info.next += 1;
            note_tail(info.tail.as_mut(), &unit);
            // Unité d'une piste d'événements (ID3 : PES ; SCTE-35 : section) : relevée.
            match (info.event, unit.kind) {
                (Some(k @ EventKind::Id3), UnitKind::Pes)
                | (Some(k @ EventKind::Scte35Section), UnitKind::Section) => {
                    self.events
                        .record(k, &unit, payload.unwrap_or_default(), sink);
                }
                _ => {}
            }
            p.ready.push(unit);
        }
        self.dirty |= p.ready.len() >= MAX_BATCH_ROWS || self.events.full();
    }

    /// Des lots prêts sont pleins (voir [`Units::take_full`]), ou un lot d'événements.
    pub(crate) fn dirty(&self) -> bool {
        self.dirty
    }

    /// Événements relevés depuis l'envoi précédent, à joindre à l'envoi des unités.
    pub(crate) fn take_events(&mut self) -> Vec<EventRow> {
        self.events.take()
    }

    /// Segments à envoyer des pistes du programme (voir [`TrackSegs::take`]).
    fn take_segments(&mut self, program: u16, epochs: &Epochs) -> Vec<TrackSegment> {
        let eps = epochs.of_program(program);
        let mut out = Vec::new();
        for (&pid, info) in &mut self.rows {
            if info.row.program == program {
                out.extend(info.segs.take(pid, eps));
            }
        }
        out
    }

    /// Lots prêts pleins, à envoyer tout de suite, avec les segments des pistes du programme.
    pub(crate) fn take_full(&mut self, epochs: &Epochs) -> Vec<(Vec<Unit>, Vec<TrackSegment>)> {
        let full: Vec<u16> = self
            .programs
            .iter()
            .filter(|(_, p)| p.ready.len() >= MAX_BATCH_ROWS)
            .map(|(&n, _)| n)
            .collect();
        let mut out = Vec::new();
        for n in full {
            let segs = self.take_segments(n, epochs);
            let Some(p) = self.programs.get_mut(&n) else {
                continue;
            };
            out.push((std::mem::take(&mut p.ready), segs));
        }
        self.dirty = false;
        out
    }

    /// Unités prêtes et segments à envoyer du programme, et l'horizon de chacune de ses pistes
    /// qui a avancé (voir le module). `finished` : l'indexation est allée au bout ; `position` :
    /// octets déjà lus.
    pub(crate) fn publish(
        &mut self,
        program: u16,
        finished: bool,
        position: u64,
        epochs: &Epochs,
    ) -> (Vec<Unit>, Vec<TrackSegment>, Vec<(u32, TrackHorizon)>) {
        let rate = self.rate(program);
        let segs = self.take_segments(program, epochs);
        let eps = epochs.of_program(program);
        let Some(p) = self.programs.get_mut(&program) else {
            return (Vec::new(), segs, Vec::new());
        };
        // Dernier PCR du programme (T-STD : borne des unités pas encore lues).
        let pcr = p
            .pcr_pid
            .and_then(|pcr| self.clocks.get(&pcr))
            .and_then(|c| c.last);
        let mut horizons = Vec::new();
        for (&pid, info) in &mut self.rows {
            if info.row.program != program {
                continue;
            }
            let state = usize::from(self.slot.get(usize::from(pid)).copied().unwrap_or(0))
                .checked_sub(1)
                .and_then(|i| self.states.get(i))
                .and_then(Option::as_ref);
            // Piste sans unité : (0, MIN), seule la position avance.
            let b =
                Self::horizon(info, state, (finished, position, rate), pcr, eps).unwrap_or(Bound {
                    seg: 0,
                    time: i64::MIN,
                });
            // Unités dont le 1er paquet précède `offset` : toutes rendues. Segment courant pas
            // encore ancré (pas envoyé, pas encore candidat) : pas au-delà de son début.
            let unanchored = info
                .segs
                .live
                .last()
                .filter(|s| s.anchor.is_none())
                .map(|s| s.first_offset);
            let offset = if finished {
                position
            } else {
                [state.and_then(TrackState::open_offset), unanchored]
                    .into_iter()
                    .flatten()
                    .fold(position, u64::min)
            };
            // (segment, instant) et position fusionnés séparément : un (segment, instant) figé
            // n'empêche pas la position d'avancer.
            let h = match info.horizon {
                None => TrackHorizon {
                    seg: b.seg,
                    time: b.time,
                    offset,
                },
                Some(old) => {
                    let st = b.max(Bound {
                        seg: old.seg,
                        time: old.time,
                    });
                    TrackHorizon {
                        seg: st.seg,
                        time: st.time,
                        offset: offset.max(old.offset),
                    }
                }
            };
            if info.horizon != Some(h) {
                info.horizon = Some(h);
                horizons.push((u32::from(pid), h));
            }
        }
        (std::mem::take(&mut p.ready), segs, horizons)
    }

    /// (segment, instant) de l'horizon de la piste `info` (voir le module) ; `state` : son
    /// extraction (aucune : plus suivie) ; `read` : (indexation finie, octets lus, débit).
    fn horizon(
        info: &TrackInfo,
        state: Option<&TrackState>,
        read: (bool, u64, Option<Rate>),
        pcr: Option<(u64, i64)>,
        eps: &[Epoch],
    ) -> Option<Bound> {
        let (finished, position, rate) = read;
        let cur = info.segs.live.last()?;
        if finished {
            return Some(Bound {
                seg: cur.seg,
                time: i64::MAX,
            });
        }
        // PES ouvert ou section en cours d'assemblage.
        let open = state
            .and_then(TrackState::open)
            .and_then(|pts| info.segs.at(pts));
        // Piste audio en retard : pas au-delà de la fin de sa dernière trame horodatée, sauf
        // piste muette (aucune trame placée) depuis plus de 2 × MARGIN_TICKS de lecture, jugé en
        // octets au débit maximal sans débit connu.
        let tail = info
            .tail
            .filter(|t| {
                let read = position.saturating_sub(t.offset);
                match rate {
                    Some(r) => r.ticks90(read) <= 2 * MARGIN_TICKS,
                    None => read <= SILENT_BYTES,
                }
            })
            .and_then(|t| t.end);
        [open, tail, info.segs.unread(pcr, eps)]
            .into_iter()
            .flatten()
            .min()
    }
}

#[cfg(test)]
#[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap)]
mod tests {
    use super::*;
    use crate::packet::parse_packet;
    use crate::testutil::psi_packets;

    /// 1 octet = 1 tick de 90 kHz.
    const RATE: Rate = Rate {
        ticks: 300,
        bytes: 1,
    };

    /// Programme 1 (PCR `pcr`) et piste `pid` de nature `kind`.
    fn program(pcr: Option<u16>, pid: u16, kind: TrackKind) -> Units {
        let mut units = Units::new();
        units.programs.insert(
            1,
            ProgramUnits {
                pcr_pid: pcr,
                ..ProgramUnits::default()
            },
        );
        add_track(&mut units, pid, kind);
        units
    }

    /// Piste `pid` de nature `kind` du programme 1.
    fn add_track(units: &mut Units, pid: u16, kind: TrackKind) {
        let unit = unit_kind(kind, 0x06).unwrap_or(UnitKind::Pes);
        units.rows.insert(
            pid,
            TrackInfo {
                row: TrackRow {
                    pid: u32::from(pid),
                    program: 1,
                    stream_type: 0x06,
                    kind,
                    unit,
                },
                next: 0,
                segs: TrackSegs::default(),
                tail: None,
                horizon: None,
                event: None,
            },
        );
    }

    const AUDIO: TrackKind = TrackKind::Audio(Some(AudioCodec::MpegAudio));

    /// Programme 1 (PCR `pcr`) et piste audio 0x101 connue.
    fn audio_program(pcr: Option<u16>) -> Units {
        program(pcr, 0x101, AUDIO)
    }

    fn fresh(offset: u64, pts33: Option<u64>) -> Fresh {
        Fresh {
            offset,
            size: 96,
            kind: UnitKind::AudioFrame,
            time_kind: if pts33.is_some() {
                TimeKind::Pts
            } else {
                TimeKind::None
            },
            pts33,
            duration: Some(2160),
            samples: None,
            damaged: false,
            payload: None,
        }
    }

    /// Unités extraites de `f` sur la piste `pid` du programme 1, prêtes.
    fn emit(units: &mut Units, pid: u16, f: Vec<Fresh>, epochs: &Epochs) -> Vec<Unit> {
        let mut f = f;
        units.emit(pid, 1, &mut f, epochs, &mut ma_core::VecSink::default());
        std::mem::take(&mut units.programs.get_mut(&1).unwrap().ready)
    }

    fn times(v: &[Unit]) -> Vec<(Option<i64>, Option<u32>, u32)> {
        v.iter().map(|u| (u.time, u.seg, u.seg_hint)).collect()
    }

    /// Paquet lu à `offset`.
    fn scanned(bytes: &[u8; 188], offset: u64) -> ScannedPacket<'_> {
        ScannedPacket {
            offset,
            index: offset / 188,
            packet: parse_packet(bytes).unwrap(),
        }
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn track_backstep_opens_segment_at_the_unit() {
        let mut units = audio_program(None);
        let none = Epochs::default();
        // 10 trames de 2160, puis un recul de moins d'1 s (même segment).
        let mut f: Vec<Fresh> = (0..10u64)
            .map(|k| fresh(k * 1000, Some(90_000 + k * 2160)))
            .collect();
        f.push(fresh(10_000, Some(90_000 + 9 * 2160 - 50_000)));
        let got = emit(&mut units, 0x101, f, &none);
        assert!(got.iter().all(|u| (u.seg, u.seg_hint) == (Some(0), 0)));
        assert_eq!(got[9].time, Some(109_440));
        assert_eq!(got[10].time, Some(109_440 - 50_000));
        // Recul de plus d'1 s sous `hi` : le segment 1 s'ouvre à l'unité même, ancré à la fin du
        // segment 0 (109 440 + 2160).
        let got = emit(
            &mut units,
            0x101,
            vec![fresh(20_000, Some(100)), fresh(21_000, Some(2260))],
            &none,
        );
        assert_eq!(
            times(&got),
            [(Some(111_600), Some(1), 1), (Some(113_760), Some(1), 1)]
        );
        let segs = units.take_segments(1, &none);
        assert_eq!(
            segs,
            [
                TrackSegment {
                    pid: 0x101,
                    seg: 0,
                    anchor_raw33: 90_000,
                    anchor: 90_000,
                    lo: 59_440,
                    hi: 109_440,
                    first_offset: 0,
                    end_offset: Some(20_000),
                },
                TrackSegment {
                    pid: 0x101,
                    seg: 1,
                    anchor_raw33: 100,
                    anchor: 111_600,
                    lo: 111_600,
                    hi: 113_760,
                    first_offset: 20_000,
                    end_offset: None,
                },
            ]
        );
        // Rien de changé : rien à renvoyer.
        assert_eq!(units.take_segments(1, &none), []);
        // Une unité datée par son arrivée (PES sans PTS) qui recule n'ouvre aucun segment.
        let mut units = program(None, 0x107, TrackKind::Data);
        let arrival = |offset, t| Fresh {
            offset,
            size: 3,
            kind: UnitKind::Pes,
            time_kind: TimeKind::Arrival,
            pts33: Some(t),
            duration: None,
            samples: None,
            damaged: false,
            payload: None,
        };
        let got = emit(
            &mut units,
            0x107,
            vec![arrival(0, 900_000), arrival(1000, 90_000)],
            &none,
        );
        assert_eq!(
            times(&got),
            [(Some(900_000), Some(0), 0), (Some(90_000), Some(0), 0)]
        );
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn track_segment_never_crosses_epoch() {
        let mut units = audio_program(Some(0x100));
        let mut epochs = Epochs::default();
        epochs.see_pcr(1, 100, 90_000 * 300, false);
        let f = (0..10u64)
            .map(|k| fresh(k * 1000, Some(90_000 + k * 2160)))
            .collect();
        emit(&mut units, 0x101, f, &epochs);
        let segs = units.take_segments(1, &epochs);
        assert_eq!((segs.len(), segs[0].end_offset), (1, None));
        // PCR à discontinuité à l'offset 50 000 : le segment 0 s'arrête à la fin de son époque.
        epochs.see_pcr(1, 50_000, 900_000 * 300, true);
        let segs = units.take_segments(1, &epochs);
        assert_eq!((segs.len(), segs[0].end_offset), (1, Some(50_000)));
        // Une trame qui commence avant la rupture (rendue après) reste dans le segment 0 ; la
        // suivante, dans la nouvelle époque, ouvre le segment 1 sans aucun recul de PTS.
        let got = emit(
            &mut units,
            0x101,
            vec![
                fresh(49_000, Some(90_000 + 10 * 2160)),
                fresh(50_188, Some(90_000 + 11 * 2160)),
                fresh(51_000, Some(90_000 + 12 * 2160)),
            ],
            &epochs,
        );
        assert_eq!(
            times(&got),
            [
                (Some(111_600), Some(0), 0),
                (Some(113_760), Some(1), 1),
                (Some(115_920), Some(1), 1)
            ]
        );
        let segs = units.take_segments(1, &epochs);
        assert_eq!(segs.len(), 2);
        assert_eq!((segs[0].hi, segs[0].end_offset), (111_600, Some(50_000)));
        assert_eq!((segs[1].first_offset, segs[1].end_offset), (50_188, None));
        // Aucun segment ne déborde la fin de son époque.
        for s in &segs {
            let e = epochs.at(1, s.first_offset).unwrap();
            assert!(match (s.end_offset, e.end_offset) {
                (Some(a), Some(b)) => a <= b,
                (_, None) => true,
                (None, Some(_)) => false,
            });
        }
    }

    /// Audio de la nouvelle base multiplexé avant le 1er PCR de sa nouvelle époque : le segment
    /// ouvert par le recul est reporté dans la nouvelle époque (une rupture, deux segments) ; un
    /// recul avant le dernier PCR de l'ancienne époque garde son propre segment.
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn backstep_before_the_new_epoch_pcr_is_one_segment() {
        for (back_at, want) in [(45_000u64, 2usize), (39_000, 3)] {
            let mut units = audio_program(Some(0x100));
            let mut epochs = Epochs::default();
            epochs.see_pcr(1, 100, 90_000 * 300, false);
            epochs.see_pcr(1, 40_000, 90_500 * 300, false);
            let f = (0..10u64)
                .map(|k| fresh(k * 1000, Some(90_000 + k * 2160)))
                .collect();
            emit(&mut units, 0x101, f, &epochs);
            // Nouvelle base (recul de PTS) lue avant le PCR qui ouvre son époque.
            let got = emit(&mut units, 0x101, vec![fresh(back_at, Some(100))], &epochs);
            assert_eq!(got[0].seg, Some(1));
            epochs.see_pcr(1, 50_000, 10 * 300, false);
            assert_eq!(epochs.of_program(1)[0].last_pcr_offset, Some(40_000));
            let got = emit(
                &mut units,
                0x101,
                vec![fresh(51_000, Some(2260)), fresh(52_000, Some(4420))],
                &epochs,
            );
            let segs = units.take_segments(1, &epochs);
            assert_eq!(segs.len(), want, "recul à {back_at}");
            let last = u32::try_from(want - 1).unwrap();
            assert!(got.iter().all(|u| u.seg == Some(last)), "recul à {back_at}");
            assert_eq!(segs[0].end_offset, Some(back_at));
            if want == 2 {
                // Le segment reporté s'étend dans la nouvelle époque, sans borne de fin.
                assert_eq!((segs[1].first_offset, segs[1].end_offset), (back_at, None));
                assert_eq!(segs[1].hi, got[1].time.unwrap());
            } else {
                // Recul dans l'ancienne base : borné par la fin de l'ancienne époque.
                assert_eq!(segs[1].end_offset, Some(50_000));
            }
        }
    }

    /// I2 (revue finale de M8-0) : entre la rupture de PCR et l'unité suivante de la piste, le
    /// segment qui sera reporté dans la nouvelle époque (l'horizon le traite déjà ainsi) part
    /// sans la fin de l'ancienne époque : publié avec `Some(fin)` puis `None`, il rendait un
    /// moment `Complete` sans unité une image qu'il couvre ensuite. Un recul avant le dernier PCR
    /// de l'ancienne époque, jamais reporté, garde cette fin.
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn segment_to_be_carried_over_is_sent_without_the_old_epoch_end() {
        for (back_at, want) in [(45_000u64, None), (39_000, Some(50_000))] {
            let mut units = audio_program(Some(0x100));
            let mut epochs = Epochs::default();
            epochs.see_pcr(1, 100, 90_000 * 300, false);
            epochs.see_pcr(1, 40_000, 90_500 * 300, false);
            let f = (0..10u64)
                .map(|k| fresh(k * 1000, Some(90_000 + k * 2160)))
                .collect();
            emit(&mut units, 0x101, f, &epochs);
            emit(&mut units, 0x101, vec![fresh(back_at, Some(100))], &epochs);
            epochs.see_pcr(1, 50_000, 10 * 300, false);
            let segs = units.take_segments(1, &epochs);
            let last = segs.last().unwrap();
            assert_eq!((last.seg, last.end_offset), (1, want), "recul à {back_at}");
            // L'unité suivante ne change pas la fin du segment 1.
            emit(&mut units, 0x101, vec![fresh(51_000, Some(2260))], &epochs);
            let segs = units.take_segments(1, &epochs);
            assert!(
                segs.iter().all(|s| s.seg != 1 || s.end_offset == want),
                "recul à {back_at} : {segs:?}"
            );
        }
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn section_takes_segment_of_first_packet() {
        const SCTE: u16 = 0x1F4;
        let mut units = program(Some(0x100), SCTE, TrackKind::Scte35);
        let row = units.rows[&SCTE].row.clone();
        units.states.push(Some(TrackState::new(&row, true, false)));
        units.slot[usize::from(SCTE)] = 1;
        let mut epochs = Epochs::default();
        let pcr = |units: &mut Units, epochs: &mut Epochs, offset: u64, t: i64, d: bool| {
            units.see_pcr(0x100, offset, t * 300, d);
            epochs.see_pcr(1, offset, t * 300, d);
        };
        let mut sink = ma_core::VecSink::default();
        // 1 octet = 1 tick.
        pcr(&mut units, &mut epochs, 0, 0, false);
        pcr(&mut units, &mut epochs, 1880, 1880, false);
        // Section de 300 octets sur deux paquets, avec un PCR à discontinuité entre eux.
        let mut long = vec![0xFC, 0x31, 0x29];
        long.resize(300, 0x42);
        let pkts = psi_packets(SCTE, &long, 0);
        assert_eq!(pkts.len(), 2);
        units.push(0, &scanned(&pkts[0], 3760), &epochs, &mut sink);
        pcr(&mut units, &mut epochs, 3948, 5_000_000, true);
        units.push(0, &scanned(&pkts[1], 4136), &epochs, &mut sink);
        // Section courte, entièrement dans la nouvelle époque.
        let mut short = vec![0xFC, 0x30, 0x11];
        short.resize(20, 0x42);
        let pkt = psi_packets(SCTE, &short, 2);
        units.push(0, &scanned(&pkt[0], 4324), &epochs, &mut sink);
        let got = std::mem::take(&mut units.programs.get_mut(&1).unwrap().ready);
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].offset, got[0].pts33, got[0].time, got[0].seg),
            (3760, Some(3760), Some(3760), Some(0))
        );
        assert_eq!(
            (got[1].offset, got[1].pts33, got[1].time, got[1].seg),
            (4324, Some(5_000_000), Some(3761), Some(1))
        );
        let segs = units.take_segments(1, &epochs);
        assert_eq!(
            segs.iter()
                .map(|s| (s.seg, s.first_offset, s.end_offset))
                .collect::<Vec<_>>(),
            [(0, 3760, Some(3948)), (1, 4324, None)]
        );
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn unit_time_is_in_track_frame() {
        // Bouclage du PTS dans le segment 0, puis recul (segment 1), trames non placées entre.
        let mut units = audio_program(None);
        let none = Epochs::default();
        let start = (1u64 << 33) - 5 * 2160;
        let mut f: Vec<Fresh> = (0..10u64)
            .map(|k| fresh(k * 1000, Some((start + k * 2160) & MASK_33)))
            .collect();
        f.push(fresh(10_000, None));
        let back = (1u64 << 33) - 200_000;
        f.extend((0..5u64).map(|k| fresh(11_000 + k * 1000, Some(back + k * 2160))));
        let got = emit(&mut units, 0x101, f, &none);
        let segs = units.take_segments(1, &none);
        assert_eq!(segs.len(), 2);
        for u in &got {
            let Some(p) = u.pts33 else {
                assert_eq!((u.time, u.seg, u.seg_hint), (None, None, 0));
                continue;
            };
            let s = segs[u.seg.unwrap() as usize];
            assert_eq!(u.seg_hint, s.seg);
            assert_eq!(
                u.time,
                Some(s.anchor + wrap_diff(p, s.anchor_raw33)),
                "unité {u:?}"
            );
            assert!((s.lo..=s.hi).contains(&u.time.unwrap()));
        }
        // Bouclage : le déroulement continue au-delà de 2^33 ; segment 1 après le segment 0.
        assert_eq!(got[9].time, Some((1 << 33) + 4 * 2160));
        assert!(segs[1].anchor > segs[0].hi);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn units_need_no_video_to_be_timed() {
        // Programme sans vidéo ni PCR : unités horodatées dans le repère de leur piste.
        let mut units = program(None, 0x101, AUDIO);
        let f = (0..4u64)
            .map(|k| fresh(k * 1000, Some(90_000 + k * 2160)))
            .collect();
        let got = emit(&mut units, 0x101, f, &Epochs::default());
        assert_eq!(
            times(&got),
            (0..4i64)
                .map(|k| (Some(90_000 + k * 2160), Some(0), 0))
                .collect::<Vec<_>>()
        );
        assert_eq!(units.take_segments(1, &Epochs::default()).len(), 1);
    }

    #[test]
    fn segments_per_track_are_bounded() {
        // Un recul de plus d'1 s à chaque unité : au plus MAX_SEGMENTS_PER_TRACK segments, le
        // dernier sans borne de fin.
        let mut units = audio_program(None);
        let none = Epochs::default();
        let n = u64::from(MAX_SEGMENTS_PER_TRACK) + 10;
        let f = (0..n)
            .map(|k| {
                fresh(
                    k * 1000,
                    Some((1u64 << 33).wrapping_sub(k * 100_000) & MASK_33),
                )
            })
            .collect();
        let got = emit(&mut units, 0x101, f, &none);
        assert_eq!(got.last().unwrap().seg, Some(MAX_SEGMENTS_PER_TRACK - 1));
        let segs = units.take_segments(1, &none);
        assert_eq!(segs.len(), MAX_SEGMENTS_PER_TRACK as usize);
        assert_eq!(segs.last().unwrap().end_offset, None);
        assert_eq!(units.rows[&0x101].segs.live.len(), 1);
    }

    #[test]
    fn arrival_follows_the_last_two_pcr() {
        let mut c = PcrClock::default();
        assert_eq!(c.arrival(0), None);
        c.see(1_000, 300 * 90_000, false);
        assert_eq!(c.arrival(5_000), Some(90_000));
        c.see(2_000, 300 * 91_000, false);
        assert_eq!(c.arrival(3_000), Some(92_000));
        assert_eq!(c.arrival(1_500), Some(90_500));
        assert_eq!(c.rate.unwrap().ticks90(1_000), 1_000);
        // PCR qui recule (discontinuité) : c1 seul, débit gardé.
        c.see(3_000, 300 * 10, false);
        assert_eq!(c.arrival(9_000), Some(10));
        assert_eq!(c.rate.unwrap().ticks90(2_000), 2_000);
        // Bouclage 33 bits de l'instant rendu.
        let mut c = PcrClock::default();
        c.see(0, 300 * ((1 << 33) + 5), false);
        assert_eq!(c.arrival(0), Some(5));
    }

    #[test]
    fn pcr_discontinuity_is_never_interpolated_across() {
        // Saut de PCR en avant de 100 s avec `discontinuity_indicator` : ni interpolation à
        // travers le saut, ni débit tiré de la paire qui l'enjambe.
        let mut c = PcrClock::default();
        c.see(1_000, 300 * 90_000, false);
        c.see(2_000, 300 * 91_000, false);
        c.see(3_000, 300 * 9_091_000, true);
        assert_eq!(c.arrival(3_500), Some(9_091_000));
        assert_eq!(c.rate.unwrap().ticks90(1_000), 1_000);
        // La paire suivante, de part et d'autre d'aucun saut, reprend l'interpolation.
        c.see(4_000, 300 * 9_092_000, false);
        assert_eq!(c.arrival(4_500), Some(9_092_500));
        // Sans l'indicateur, le même saut serait pris pour un débit.
        let mut d = PcrClock::default();
        d.see(1_000, 300 * 90_000, false);
        d.see(2_000, 300 * 91_000, false);
        d.see(3_000, 300 * 9_091_000, false);
        assert_eq!(d.rate.unwrap().ticks90(1_000), 9_000_000);
    }

    #[test]
    fn track_kinds_follow_the_stream_kinds() {
        use crate::tables::AudioKind::{Aac, AacLatm, Ac3, Ac4, Eac3, Mpeg};
        let cases = [
            (StreamKind::Video(None), TrackKind::VideoOther),
            (StreamKind::Audio(None), TrackKind::Audio(None)),
            (StreamKind::Audio(Some(Ac4)), TrackKind::Audio(None)),
            (
                StreamKind::Audio(Some(Aac)),
                TrackKind::Audio(Some(AudioCodec::AacAdts)),
            ),
            (
                StreamKind::Audio(Some(AacLatm)),
                TrackKind::Audio(Some(AudioCodec::AacLatm)),
            ),
            (
                StreamKind::Audio(Some(Ac3)),
                TrackKind::Audio(Some(AudioCodec::Ac3)),
            ),
            (
                StreamKind::Audio(Some(Eac3)),
                TrackKind::Audio(Some(AudioCodec::Eac3)),
            ),
            (
                StreamKind::Audio(Some(Mpeg)),
                TrackKind::Audio(Some(AudioCodec::MpegAudio)),
            ),
            (StreamKind::Subtitles, TrackKind::Subtitles),
            (StreamKind::Teletext, TrackKind::Teletext),
            (StreamKind::Scte35, TrackKind::Scte35),
            (StreamKind::Data, TrackKind::Data),
        ];
        for (s, t) in cases {
            assert_eq!(track_kind(s), t);
        }
        assert_eq!(unit_kind(TrackKind::Data, 0x05), Some(UnitKind::Section));
        assert_eq!(unit_kind(TrackKind::Data, 0x06), None);
        assert_eq!(unit_kind(TrackKind::Scte35, 0x86), Some(UnitKind::Section));
        assert_eq!(unit_kind(TrackKind::Audio(None), 0x06), Some(UnitKind::Pes));
        assert_eq!(unit_kind(TrackKind::VideoOther, 0xEA), Some(UnitKind::Pes));
        assert_eq!(
            unit_kind(TrackKind::Audio(Some(AudioCodec::Ac3)), 0x81),
            Some(UnitKind::AudioFrame)
        );
        // Règle publique des flux de la PMT : celle des pistes (AC-4 non découpé en trames).
        assert_eq!(
            stream_unit(StreamKind::Audio(Some(AudioKind::Aac)), 0x0F),
            Some(UnitKind::AudioFrame)
        );
        assert_eq!(
            stream_unit(StreamKind::Audio(Some(AudioKind::Ac4)), 0x06),
            Some(UnitKind::Pes)
        );
        assert_eq!(
            stream_unit(StreamKind::Scte35, 0x86),
            Some(UnitKind::Section)
        );
    }

    /// PES horodaté (sous-titres) à `offset`.
    fn pes(offset: u64, pts33: u64) -> Fresh {
        Fresh {
            offset,
            size: 96,
            kind: UnitKind::Pes,
            time_kind: TimeKind::Pts,
            pts33: Some(pts33),
            duration: None,
            samples: None,
            damaged: false,
            payload: None,
        }
    }

    const SUB: u16 = 0x102;

    /// (segment, instant) d'un horizon.
    fn h(seg: u32, time: i64) -> (u32, i64) {
        (seg, time)
    }

    fn st(x: TrackHorizon) -> (u32, i64) {
        (x.seg, x.time)
    }

    /// Horizon publié de la piste `pid` (s'il a avancé) ; lecture à `position`.
    fn horizon_of(
        units: &mut Units,
        pid: u16,
        finished: bool,
        position: u64,
        epochs: &Epochs,
    ) -> Option<(u32, i64)> {
        publish_of(units, pid, finished, position, epochs).map(st)
    }

    /// Horizon complet publié de la piste `pid` (s'il a changé).
    fn publish_of(
        units: &mut Units,
        pid: u16,
        finished: bool,
        position: u64,
        epochs: &Epochs,
    ) -> Option<TrackHorizon> {
        let (_, _, hs) = units.publish(1, finished, position, epochs);
        hs.into_iter().find(|x| x.0 == u32::from(pid)).map(|x| x.1)
    }

    /// PCR (instant en ticks de 90 kHz) vu par l'horloge du PID 0x100 et par les époques.
    fn see_pcr(units: &mut Units, epochs: &mut Epochs, offset: u64, t: i64, d: bool) {
        units.see_pcr(0x100, offset, t * 300, d);
        epochs.see_pcr(1, offset, t * 300, d);
    }

    #[test]
    fn horizon_never_moves_back() {
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 0, 90_000, false);
        emit(&mut units, SUB, vec![pes(100, 100_000)], &epochs);
        see_pcr(&mut units, &mut epochs, 200, 1_000_000, false);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 300, &epochs),
            Some(h(0, 1_000_000))
        );
        // Dernier PCR qui le tirerait en arrière (même époque) : (segment, instant) ne recule
        // pas ; même position : rien n'est publié.
        units.see_pcr(0x100, 400, 900_000 * 300, false);
        assert_eq!(horizon_of(&mut units, SUB, false, 300, &epochs), None);
        // La position avance seule, (segment, instant) figé.
        assert_eq!(
            publish_of(&mut units, SUB, false, 500, &epochs),
            Some(TrackHorizon {
                seg: 0,
                time: 1_000_000,
                offset: 500
            })
        );
        // Fin de l'indexation : tout est définitif, position = fin du fichier.
        assert_eq!(
            publish_of(&mut units, SUB, true, 9_000, &epochs),
            Some(TrackHorizon {
                seg: 0,
                time: i64::MAX,
                offset: 9_000
            })
        );
        assert_eq!(
            units.publish(2, true, 500, &epochs),
            (Vec::new(), Vec::new(), Vec::new())
        );
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn late_audio_holds_its_horizon() {
        // Audio multiplexé 3 s après la vidéo : ses trames arrivent quand le PCR a 3 s d'avance
        // sur elles. Son horizon reste à la fin de sa dernière trame, 3 s sous le PCR ; une piste
        // de sous-titres du même programme suit le PCR.
        let mut units = audio_program(Some(0x100));
        add_track(&mut units, SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 0, 0, false);
        let f = (0..10u64)
            .map(|k| fresh(1_000 + k * 1_000, Some(60_000 + k * 2160)))
            .collect();
        emit(&mut units, 0x101, f, &epochs);
        emit(&mut units, SUB, vec![pes(500, 50_000)], &epochs);
        let end = 60_000 + 10 * 2160;
        let pcr = end + 3 * 90_000;
        // 1 octet = 1 tick : la piste audio a été lue il y a moins de 4 s.
        see_pcr(&mut units, &mut epochs, 12_000, pcr, false);
        let (_, _, hs) = units.publish(1, false, 12_000, &epochs);
        let hs: Vec<_> = hs.into_iter().map(|(p, x)| (p, st(x))).collect();
        assert_eq!(hs, [(0x101, h(0, end)), (u32::from(SUB), h(0, pcr))]);
        assert_eq!(pcr - end, 270_000);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn silent_track_horizon_follows_pcr() {
        // Sous-titres : une unité dans l'époque 0, puis une rupture de PCR ; tant que la piste n'a
        // rien dans la nouvelle époque, tout son segment 0 est définitif (`(1, MIN)`). Sa 1re
        // unité ouvre le segment 1 (ancré à la fin du segment 0) ; muette ensuite pendant 5 s,
        // son horizon est le dernier PCR traduit dans ce segment.
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 100, 900_000, false);
        emit(&mut units, SUB, vec![pes(200, 900_000)], &epochs);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 300, &epochs),
            Some(h(0, 900_000))
        );
        see_pcr(&mut units, &mut epochs, 1_000, 10_000, true);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 1_100, &epochs),
            Some(h(1, i64::MIN))
        );
        let got = emit(&mut units, SUB, vec![pes(1_100, 28_000)], &epochs);
        assert_eq!(times(&got), [(Some(900_001), Some(1), 1)]);
        see_pcr(&mut units, &mut epochs, 50_000, 28_000 + 450_000, false);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 50_100, &epochs),
            Some(h(1, 900_001 + 450_000))
        );
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn open_pes_bounds_the_horizon() {
        // PES ouvert (pas encore rendu) : son instant borne l'horizon de sa piste, dans son
        // repère, quelle que soit l'avance du PCR.
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 0, 0, false);
        emit(&mut units, SUB, vec![pes(100, 90_000)], &epochs);
        let mut state = TrackState::new(&units.rows[&SUB].row.clone(), true, false);
        let Extractor::Pes(p) = &mut state.ex else {
            panic!("{:?}", state.pid);
        };
        p.open = Some(OpenPes {
            unit: pes(200, 95_000),
        });
        units.states.push(Some(state));
        units.slot[usize::from(SUB)] = 1;
        see_pcr(&mut units, &mut epochs, 10_000, 500_000, false);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 10_000, &epochs),
            Some(h(0, 95_000))
        );
    }

    #[test]
    fn unplaced_frames_do_not_refresh_the_tail() {
        // Débit connu (1 octet = 1 tick) : une piste qui ne produit plus que des trames non
        // placées est jugée muette après 2 × MARGIN_TICKS de lecture, et suit alors le PCR.
        let mut units = audio_program(Some(0x100));
        units.clocks.insert(
            0x100,
            PcrClock {
                prev: None,
                last: Some((500, 10_000_000 * 300)),
                rate: Some(RATE),
            },
        );
        let none = Epochs::default();
        emit(&mut units, 0x101, vec![fresh(1_000, Some(90_000))], &none);
        let tail = units.rows[&0x101].tail.unwrap();
        assert_eq!(
            (tail.offset, tail.end),
            (
                1_000,
                Some(Bound {
                    seg: 0,
                    time: 92_160
                })
            )
        );
        emit(
            &mut units,
            0x101,
            vec![fresh(2_000, None), fresh(3_000, None)],
            &none,
        );
        assert_eq!(
            units.rows[&0x101].tail.unwrap().offset,
            1_000,
            "non placées : traîne inchangée"
        );
        let position = 1_000 + 2 * MARGIN_TICKS as u64;
        assert_eq!(
            horizon_of(&mut units, 0x101, false, position, &none),
            Some(h(0, 92_160))
        );
        assert_eq!(
            horizon_of(&mut units, 0x101, false, position + 1, &none),
            Some(h(0, 10_000_000))
        );
    }

    #[test]
    fn without_rate_silence_is_judged_in_bytes() {
        // Un seul PCR (aucun débit) : une piste audio dont rien n'est lu depuis plus de
        // SILENT_BYTES ne borne plus l'horizon ; chaque borne avec son voisin.
        let mut units = audio_program(Some(0x100));
        units.clocks.insert(
            0x100,
            PcrClock {
                prev: None,
                last: Some((500, 1_000_000 * 300)),
                rate: None,
            },
        );
        let none = Epochs::default();
        emit(&mut units, 0x101, vec![fresh(1_000, Some(90_000))], &none);
        assert_eq!(
            horizon_of(&mut units, 0x101, false, 1_000 + SILENT_BYTES, &none),
            Some(h(0, 92_160))
        );
        assert_eq!(
            horizon_of(&mut units, 0x101, false, 1_000 + SILENT_BYTES + 1, &none),
            Some(h(0, 1_000_000))
        );
        assert_eq!(SILENT_BYTES, 4 * 270_000_000 / 8);
    }

    /// Horloge de PCR : `prev`, `last` (offset, instant en ticks de 90 kHz).
    fn clock(prev: Option<(u64, i64)>, last: (u64, i64)) -> PcrClock {
        let mut c = PcrClock {
            prev: prev.map(|(o, t)| (o, t * 300)),
            last: Some((last.0, last.1 * 300)),
            rate: None,
        };
        if let Some((o0, t0)) = prev {
            c.rate = Some(Rate {
                ticks: u128::try_from((last.1 - t0) * 300).unwrap(),
                bytes: u128::from(last.0 - o0),
            });
        }
        c
    }

    /// Sous-titres du programme 1 (PCR 0x100, horloge `c`), une unité de PTS 0 à l'offset 0.
    fn sub_with_clock(c: Option<PcrClock>) -> Units {
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        emit(&mut units, SUB, vec![pes(0, 0)], &Epochs::default());
        if let Some(c) = c {
            units.clocks.insert(0x100, c);
        }
        units
    }

    #[test]
    fn last_pcr_bounds_the_horizon() {
        // Dernier PCR à 10 000 (90 kHz) : seule la lecture borne, par la valeur du PCR, quelle
        // que soit la position ; au-delà de `hi` de la piste aussi (piste muette).
        let none = Epochs::default();
        let c = clock(Some((0, 0)), (10_000, 10_000));
        for position in [10_000, 10_001, 5_000_000] {
            assert_eq!(
                horizon_of(&mut sub_with_clock(Some(c)), SUB, false, position, &none),
                Some(h(0, 10_000)),
                "{position}"
            );
        }
        // Fin d'indexation : plus de borne de lecture.
        assert_eq!(
            horizon_of(&mut sub_with_clock(Some(c)), SUB, true, 0, &none),
            Some(h(0, i64::MAX))
        );
        // Sans PCR : `hi − MARGIN_TICKS` (une unité qui reste dans le segment ne recule pas
        // de plus d'1 s sous `hi`).
        assert_eq!(
            horizon_of(&mut sub_with_clock(None), SUB, false, 0, &none),
            Some(h(0, -MARGIN_TICKS))
        );
        // Piste sans unité : (0, MIN), seule la position renseigne, et elle avance.
        let mut empty = program(Some(0x100), SUB, TrackKind::Subtitles);
        empty.clocks.insert(0x100, c);
        for position in [100, 5_000] {
            assert_eq!(
                publish_of(&mut empty, SUB, false, position, &none),
                Some(TrackHorizon {
                    seg: 0,
                    time: i64::MIN,
                    offset: position
                })
            );
        }
    }

    #[test]
    fn open_units_hold_the_offset() {
        // PES ouvert à l'offset 200 : la position de l'horizon s'y arrête ; refermé (rendu), elle
        // rejoint la lecture.
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let none = Epochs::default();
        let mut state = TrackState::new(&units.rows[&SUB].row.clone(), true, false);
        let Extractor::Pes(p) = &mut state.ex else {
            panic!("{:?}", state.pid);
        };
        p.open = Some(OpenPes {
            unit: pes(200, 95_000),
        });
        units.states.push(Some(state));
        units.slot[usize::from(SUB)] = 1;
        assert_eq!(
            publish_of(&mut units, SUB, false, 10_000, &none).map(|x| x.offset),
            Some(200)
        );
        let Some(Some(TrackState {
            ex: Extractor::Pes(p),
            ..
        })) = units.states.get_mut(0)
        else {
            panic!("pas de PES");
        };
        let mut out = Vec::new();
        p.close(&mut out);
        emit(&mut units, SUB, out, &none);
        assert_eq!(
            publish_of(&mut units, SUB, false, 10_000, &none).map(|x| x.offset),
            Some(10_000)
        );
    }

    #[test]
    fn silent_track_offset_advances_across_a_pcr_break() {
        // Piste muette depuis une rupture de PCR : (1, MIN) reste, la position avance.
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 100, 900_000, false);
        emit(&mut units, SUB, vec![pes(200, 900_000)], &epochs);
        see_pcr(&mut units, &mut epochs, 1_000, 10_000, true);
        let mut last = 0;
        for (i, position) in [1_100u64, 20_000, 60_000].into_iter().enumerate() {
            see_pcr(
                &mut units,
                &mut epochs,
                position - 50,
                10_000 + 1000 * i as i64,
                false,
            );
            let got = publish_of(&mut units, SUB, false, position, &epochs).unwrap();
            assert_eq!(st(got), h(1, i64::MIN));
            assert!(got.offset > last);
            last = got.offset;
        }
    }

    #[test]
    fn rate_change_never_lets_the_horizon_pass_a_later_unit() {
        // N2 : PCR toutes les 100 ms à 1 tick par octet, puis le débit est multiplié par 4. Juste
        // avant le PCR suivant, l'arrivée extrapolée de la position (44 999) dépasse de 300 ms
        // celle d'une unité lue après ce PCR (~18 000) ; la borne par la valeur du dernier PCR
        // (9 000) ne la dépasse jamais.
        let mut c = clock(Some((0, 0)), (9_000, 9_000));
        assert_eq!(c.arrival(44_999), Some(44_999));
        let got = horizon_of(
            &mut sub_with_clock(Some(c)),
            SUB,
            false,
            44_999,
            &Epochs::default(),
        )
        .unwrap();
        assert_eq!(got, h(0, 9_000));
        c.see(45_000, 18_000 * 300, false);
        let later = i64::try_from(c.arrival(45_100).unwrap()).unwrap();
        assert!((18_000..18_100).contains(&later), "{later}");
        assert!(got.1 <= later);
    }

    #[test]
    fn pcr_of_another_base_is_never_translated() {
        // N3 : nouvelle base vue par la piste avant son 1er PCR (recul de PTS dans l'époque 0) :
        // le PCR de l'ancienne base n'est pas traduit dans le segment 1, `hi − MARGIN_TICKS` ;
        // une fois la nouvelle époque arrivée (segment 1 reporté dans elle), son PCR l'est.
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 100, 900_000, false);
        emit(&mut units, SUB, vec![pes(200, 900_000)], &epochs);
        see_pcr(&mut units, &mut epochs, 300, 905_000, false);
        let got = emit(&mut units, SUB, vec![pes(400, 10_000)], &epochs);
        assert_eq!(times(&got), [(Some(900_001), Some(1), 1)]);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 500, &epochs),
            Some(h(1, 900_001 - MARGIN_TICKS))
        );
        see_pcr(&mut units, &mut epochs, 600, 20_000, true);
        assert_eq!(
            horizon_of(&mut units, SUB, false, 700, &epochs),
            Some(h(1, 900_001 + 10_000))
        );
        // La prochaine unité reste bien dans le segment 1.
        let got = emit(&mut units, SUB, vec![pes(800, 30_000)], &epochs);
        assert_eq!(times(&got), [(Some(920_001), Some(1), 1)]);
    }
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn unanchored_segment_holds_the_offset() {
        // Rupture de PCR puis 1er PES sans PTS : le segment 1 est ouvert sans ancre, pas encore
        // envoyé. La position de l'horizon ne dépasse pas son début tant qu'il n'est pas ancré
        // (une image du segment 0 couverte n'en ferait pas un candidat, puis le deviendrait :
        // un `Complete` qui change) ; ancré par une unité horodatée, elle rejoint la lecture.
        let mut units = program(Some(0x100), SUB, TrackKind::Subtitles);
        let mut epochs = Epochs::default();
        see_pcr(&mut units, &mut epochs, 100, 900_000, false);
        emit(&mut units, SUB, vec![pes(200, 900_000)], &epochs);
        see_pcr(&mut units, &mut epochs, 1_000, 10_000, true);
        let untimed = Fresh {
            pts33: None,
            time_kind: TimeKind::None,
            ..pes(1_200, 0)
        };
        let got = emit(&mut units, SUB, vec![untimed], &epochs);
        assert_eq!(times(&got), [(None, None, 1)]);
        see_pcr(&mut units, &mut epochs, 4_900, 13_900, false);
        let got = publish_of(&mut units, SUB, false, 5_000, &epochs).unwrap();
        assert_eq!(got.offset, 1_200);
        emit(&mut units, SUB, vec![pes(6_000, 15_000)], &epochs);
        let got = publish_of(&mut units, SUB, false, 7_000, &epochs).unwrap();
        assert_eq!(got.offset, 7_000);
    }
}
