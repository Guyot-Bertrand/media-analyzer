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
//! # Repère de l'index (§10.5)
//!
//! À son extraction, une unité reçoit `seg_hint` = segment courant (h) de la vidéo de référence
//! de son programme (1re vidéo analysée et indexée, dans l'ordre de la PMT). Elle attend dans une
//! file par programme, résolue à chaque publication :
//!
//! - `t_s(u) = anchor(s) + wrap_diff(u.pts33, anchor_raw33(s))` ;
//! - `fits(s, u)` : `lo(s) − MARGIN_TICKS ≤ t_s(u) ≤ hi(s) + MARGIN_TICKS`, sans borne haute
//!   pour le dernier segment publié tant que l'indexation n'est pas finie et qu'aucun segment
//!   suivant n'est encore ouvert ;
//! - u est résoluble si h est publié et si h+1 est publié, ou `hi(h) ≥ t_h(u) + MARGIN_TICKS`
//!   (et, PCR connu, la dernière AU traitée par l'indexation de la vidéo de référence est à plus
//!   de `MARGIN_TICKS` d'arrivée au-delà de l'unité, pour qu'un changement de segment proche
//!   soit déjà vu), ou l'indexation est finie, ou la file est pleine : elle ne dépasse jamais
//!   [`MAX_PENDING_UNITS`] ; la plus ancienne sort, puis la file est ramenée à 7/8 de sa borne,
//!   unités résolues de force comme en fin de fichier (borne `hi + MARGIN_TICKS`, h non publié :
//!   non alignée), pour que le résultat ne dépende pas de la pression sur la file ;
//! - **C15** : h est retenu si `fits(h, u)` et si l'unité n'est pas à moins de `MARGIN_TICKS`
//!   (distance en octets convertie par le débit du PCR) d'un changement de segment réellement
//!   présent dans le fichier (début de h s'il a un prédécesseur, début de h+1 s'il existe) ;
//!   près d'un changement, `C = {s ∈ {h−1, h, h+1} publié | fits(s, u)}` : |C| = 1 ⇒ ce
//!   segment, sinon **non alignée** (`time = None`, jamais rattachée au hasard). Sans débit
//!   connu, la proximité d'un changement existant est supposée ;
//! - programme sans vidéo de référence, ou `pts33 = None` : `time = None` sans attente ; la
//!   vidéo de référence d'un programme change (PMT) : ses unités en attente sont déclarées non
//!   alignées (leur `seg_hint` désignait l'ancienne) ;
//! - **horizon** du programme, envoyé avec les unités, qui ne recule jamais : minimum de
//!   `hi(dernier segment publié)` ; pour chaque unité en attente, chaque PES ouvert et chaque
//!   section en cours d'assemblage (arrivée de son 1er paquet), de `min(t_s(u) −
//!   MARGIN_TICKS)` sur les segments publiés de {h−1, h, h+1} (ses seuls rattachements
//!   possibles : une trame de l'ancien programme lue après le RAP du nouveau peut finir dans
//!   h−1), ou de `hi(dernier publié) − MARGIN_TICKS` si h n'est pas publié ; et,
//!   tant que l'indexation n'est pas finie, de la fin de la dernière trame alignée de chaque
//!   piste audio du programme (audio en retard de plus de 2 s sur la vidéo publiée, pas encore
//!   lu), sauf piste muette — aucune trame placée (`pts33` présent) — depuis plus de
//!   2 × `MARGIN_TICKS` de lecture (au débit du PCR ; sans PCR, plus de `SILENT_BYTES`
//!   octets, 4 s au débit TS maximal) ; et, PCR connu et indexation non finie, de la valeur du
//!   dernier PCR reçu ramenée dans le repère de l'index : une unité pas encore lue (section,
//!   PES, trame de toute piste) n'a jamais un instant antérieur (T-STD) ; `hi − MARGIN_TICKS`
//!   après un PCR à discontinuité plus récent que le dernier segment publié ;
//! - **indexation arrêtée** (annulation, erreur de lecture ou de base) : c'est terminal pour les
//!   unités ; celles en attente ne sont jamais écrites et l'horizon reste figé à sa dernière
//!   valeur (seule une indexation allée au bout résout tout et porte l'horizon à `hi`).

use std::collections::{BTreeMap, VecDeque};

use ma_core::{
    AudioCodec, Family, Message, MessageSink, Param, Severity, TimeKind, TrackKind, Unit, UnitKind,
};
use ma_es::{AudioFrame, AudioFramer, MAX_AUDIO_FRAME_BYTES, audio_framer, ticks_for_samples};
use ma_store::{MAX_BATCH_ROWS, TrackRow};

use crate::index::Segment;
use crate::messages::AUDIO_RESYNC;
use crate::pes::PesAssembler;
use crate::psi::{Section, SectionAssembler};
use crate::scan::ScannedPacket;
use crate::structure::TsStructure;
use crate::tables::{AudioKind, StreamKind};

/// Fenêtre autour d'un segment (2 s) : rattachement d'une unité et proximité d'un changement.
pub const MARGIN_TICKS: i64 = 180_000;
/// Unités en attente de résolution au plus, par programme.
pub const MAX_PENDING_UNITS: usize = 65_536;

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
/// Après un débordement, la file est ramenée à ce nombre d'unités.
const DRAIN_TO: usize = MAX_PENDING_UNITS - MAX_PENDING_UNITS / 8;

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
    /// Offset du dernier PCR à `discontinuity_indicator`.
    discontinuity_at: Option<u64>,
}

impl PcrClock {
    /// PCR vu ; `discontinuity` (`discontinuity_indicator`) : nouvelle base de temps, aucune
    /// interpolation ni débit à travers le saut.
    fn see(&mut self, offset: u64, pcr: i64, discontinuity: bool) {
        self.prev = if discontinuity { None } else { self.last };
        if discontinuity {
            self.discontinuity_at = Some(offset);
        }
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
#[derive(Debug, Clone, Copy)]
struct Fresh {
    offset: u64,
    size: u64,
    kind: UnitKind,
    time_kind: TimeKind,
    pts33: Option<u64>,
    duration: Option<u32>,
    damaged: bool,
    hint: u32,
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

    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        hint: u32,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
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
        self.drain(hint, out);
        self.report(pid, pkt.offset, sink);
        self.prune();
    }

    fn finish(
        &mut self,
        pid: u16,
        at: u64,
        hint: u32,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        self.framer.finish(&mut self.frames);
        self.drain(hint, out);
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

    fn drain(&mut self, hint: u32, out: &mut Vec<Fresh>) {
        let frames = std::mem::take(&mut self.frames);
        for f in &frames {
            out.push(self.time(f, hint));
            self.floor = self.floor.max(f.end);
        }
        self.frames = frames;
        self.frames.clear();
    }

    /// Horodatage d'une trame (voir le module).
    fn time(&mut self, f: &AudioFrame, hint: u32) -> Fresh {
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
            damaged: f.damaged,
            hint,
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
#[derive(Debug, Clone, Copy)]
struct OpenPes {
    unit: Fresh,
}

/// Piste dont l'unité est le PES.
struct PesUnits {
    asm: PesAssembler,
    open: Option<OpenPes>,
}

impl PesUnits {
    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        hint: u32,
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
                    damaged: false,
                    hint,
                },
            });
        } else if let Some(o) = self.open.as_mut() {
            o.unit.damaged |= c.gap_before;
        }
        if let Some(o) = self.open.as_mut() {
            o.unit.size += c.data.len() as u64;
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
    /// paquet de début, arrivée calculée à la lecture de ce paquet et segment courant d'alors. Elle
    /// borne l'horizon tant qu'elle s'assemble (comme un PES ouvert) ; oubliée quand l'assembleur
    /// l'émet ou l'abandonne.
    pending: Option<SectionStart>,
}

/// Début d'une section : paquet à PUSI où elle commence, instant d'arrivée calculé à la lecture
/// de ce paquet (une section sur plusieurs paquets est datée par les deux derniers PCR avant son
/// début, jamais par l'horloge de son émission) et segment courant.
#[derive(Debug, Clone, Copy)]
struct SectionStart {
    offset: u64,
    time: (Option<u64>, TimeKind),
    hint: u32,
}

impl SectionUnits {
    fn new(pid: u16) -> Self {
        SectionUnits {
            asm: SectionAssembler::new(pid),
            done: Vec::new(),
            pending: None,
        }
    }

    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        hint: u32,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        // Paquets de la piste seulement (`Units` aiguille par PID). Seul un paquet à PUSI peut
        // faire commencer une section : son arrivée est calculée maintenant, à sa lecture.
        let here = pkt.packet.header.pusi.then(|| SectionStart {
            offset: pkt.offset,
            time: arrival(clock, pkt.offset),
            hint,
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
            out.push(Fresh {
                offset: s.offset,
                size: s.len as u64,
                kind: UnitKind::Section,
                time_kind,
                pts33,
                duration: None,
                damaged: !s.crc_ok,
                hint,
            });
        }
        // Section encore en cours après ce paquet (commencée avant ou dans ce paquet) ; une
        // section abandonnée par l'assembleur (paquet perdu, données invalides) est oubliée.
        self.pending = self.asm.pending_start().map(|o| {
            start_at(o).unwrap_or(SectionStart {
                offset: o,
                time: (None, TimeKind::None),
                hint,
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

/// Extraction d'une piste en cours.
struct TrackState {
    pid: u16,
    program: u16,
    ex: Extractor,
}

impl TrackState {
    fn new(row: &TrackRow, decided: bool) -> Self {
        let ex = match (row.kind, row.unit) {
            (TrackKind::Audio(Some(codec)), UnitKind::AudioFrame) => {
                Extractor::Audio(Box::new(AudioUnits::new(row.pid, codec)))
            }
            (_, UnitKind::Section) => Extractor::Section(SectionUnits::new(row.pid)),
            _ if !decided => Extractor::Undecided,
            _ => Extractor::Pes(PesUnits {
                asm: PesAssembler::new(row.pid),
                open: None,
            }),
        };
        TrackState {
            pid: row.pid,
            program: row.program,
            ex,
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
            self.ex = Extractor::Pes(PesUnits {
                asm: PesAssembler::new(self.pid),
                open: None,
            });
            Some(UnitKind::Pes)
        } else {
            self.ex = Extractor::Section(SectionUnits::new(self.pid));
            Some(UnitKind::Section)
        }
    }

    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        hint: u32,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        match &mut self.ex {
            Extractor::Audio(a) => a.push(pkt, hint, sink, out),
            Extractor::Pes(p) => p.push(pkt, clock, hint, sink, out),
            Extractor::Section(s) => s.push(pkt, clock, hint, sink, out),
            Extractor::Undecided => {}
        }
    }

    fn finish(&mut self, at: u64, hint: u32, sink: &mut dyn MessageSink, out: &mut Vec<Fresh>) {
        match &mut self.ex {
            Extractor::Audio(a) => a.finish(self.pid, at, hint, sink, out),
            Extractor::Pes(p) => p.close(out),
            Extractor::Section(_) | Extractor::Undecided => {}
        }
    }

    /// Unité commencée mais pas encore rendue (PES ouvert, section en cours d'assemblage : la
    /// plus ancienne), pour l'horizon : `(pts33, seg_hint)`.
    fn open(&self) -> Option<(u64, u32)> {
        match &self.ex {
            Extractor::Pes(PesUnits { open: Some(o), .. }) => Some((o.unit.pts33?, o.unit.hint)),
            Extractor::Section(s) => s.pending.and_then(|f| Some((f.time.0?, f.hint))),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ repère de l'index

/// Repère de la vidéo de référence d'un programme vu à la résolution.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefView<'a> {
    /// Segments publiés, dans l'ordre.
    pub segs: &'a [Segment],
    /// Segments ouverts par l'indexeur mais pas encore publiés : (segment, offset du début).
    pub opened: &'a [(u32, u64)],
    pub finished: bool,
    /// Octets déjà lus.
    pub position: u64,
    /// Offset du paquet de la dernière AU de la vidéo de référence traitée par son indexation
    /// (en retard de quelques AU sur `position`) : un changement de segment n'est connu qu'une
    /// fois cette AU traitée.
    pub video_at: u64,
}

impl RefView<'_> {
    fn find(&self, seg: u32) -> Option<&Segment> {
        let i = self.segs.partition_point(|s| s.seg < seg);
        self.segs.get(i).filter(|s| s.seg == seg)
    }

    /// Le segment publié `s` est le dernier connu et l'indexation continue : pas de borne haute.
    fn open_ended(&self, s: &Segment) -> bool {
        !self.finished
            && self.segs.last().is_some_and(|l| l.seg == s.seg)
            && self.opened.iter().all(|&(o, _)| o <= s.seg)
    }

    fn fits(&self, s: &Segment, t: i64) -> bool {
        t >= s.lo.saturating_sub(MARGIN_TICKS)
            && (self.open_ended(s) || t <= s.hi.saturating_add(MARGIN_TICKS))
    }

    /// Offset du début du segment `seg` s'il commence par un changement présent dans le fichier.
    fn change_at(&self, seg: u32) -> Option<u64> {
        if self.segs.first().is_some_and(|f| f.seg >= seg) {
            return None;
        }
        self.find(seg).map(|s| s.start_offset).or_else(|| {
            self.opened
                .iter()
                .find(|&&(o, _)| o == seg)
                .map(|&(_, off)| off)
        })
    }
}

/// Instant de `pts33` dans le repère du segment `s`.
fn t_of(s: &Segment, pts33: u64) -> i64 {
    s.anchor.saturating_add(wrap_diff(pts33, s.anchor_raw33))
}

/// Issue de la résolution d'une unité en attente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Wait,
    /// `(time, seg)`, ou non alignée.
    Done(Option<(i64, u32)>),
}

/// Résout l'unité `u` (`pts33` présent) ; `forced` : sortie de la file par débordement.
fn resolve(u: &Unit, rate: Option<Rate>, view: &RefView<'_>, forced: bool) -> Outcome {
    let Some(p) = u.pts33 else {
        return Outcome::Done(None);
    };
    // Sortie forcée : bornée comme en fin de fichier (`hi + MARGIN_TICKS`), pour que le résultat
    // ne dépende pas de la pression sur la file.
    let forced_view = RefView {
        finished: true,
        ..*view
    };
    let view = if forced { &forced_view } else { view };
    let h = u.seg_hint;
    let Some(sh) = view.find(h) else {
        return if forced || view.finished {
            Outcome::Done(None)
        } else {
            Outcome::Wait
        };
    };
    let t_h = t_of(sh, p);
    let next = h.checked_add(1).and_then(|n| view.find(n));
    let passed =
        rate.is_none_or(|r| r.ticks90(view.video_at.saturating_sub(u.offset)) >= MARGIN_TICKS);
    let ready = forced
        || view.finished
        || next.is_some()
        || (sh.hi >= t_h.saturating_add(MARGIN_TICKS) && passed);
    if !ready {
        return Outcome::Wait;
    }
    let changes = [Some(h), h.checked_add(1)]
        .into_iter()
        .flatten()
        .filter_map(|s| view.change_at(s));
    let near = match rate {
        Some(r) => changes
            .into_iter()
            .any(|off| r.ticks90(off.abs_diff(u.offset)) < MARGIN_TICKS),
        None => changes.count() > 0,
    };
    if !near {
        return Outcome::Done(view.fits(sh, t_h).then_some((t_h, h)));
    }
    // Près d'un segment suivant ouvert mais pas encore publié : ses bornes manquent.
    let unpublished_next =
        next.is_none() && h.checked_add(1).and_then(|n| view.change_at(n)).is_some();
    if unpublished_next && !forced && !view.finished {
        return Outcome::Wait;
    }
    let mut found = None;
    let mut count = 0;
    for s in [h.checked_sub(1), Some(h), h.checked_add(1)]
        .into_iter()
        .flatten()
        .filter_map(|s| view.find(s))
    {
        let t = t_of(s, p);
        if view.fits(s, t) {
            count += 1;
            found = Some((t, s.seg));
        }
    }
    Outcome::Done(found.filter(|_| count == 1))
}

// ------------------------------------------------------------------ toutes les pistes

/// File d'un programme.
#[derive(Debug, Default)]
struct ProgramUnits {
    /// Vidéo de référence (indexée).
    reference: Option<u16>,
    pcr_pid: Option<u16>,
    /// File d'attente, jamais plus de `MAX_PENDING_UNITS` unités.
    pending: VecDeque<Unit>,
    /// Plus anciennes unités sorties de la file pleine, à résoudre de force.
    spill: Vec<Unit>,
    /// Unités résolues, à envoyer.
    ready: Vec<Unit>,
    /// Dernier horizon envoyé.
    horizon: Option<i64>,
}

/// Dernière trame d'une piste audio : instant de fin (repère de l'index) de la plus tardive
/// trame alignée, et offset de la dernière trame extraite.
#[derive(Debug, Clone, Copy)]
struct Tail {
    program: u16,
    end: Option<i64>,
    offset: u64,
}

/// Fin de la trame audio alignée `u` dans la piste.
fn note_tail(tails: &mut BTreeMap<u16, Tail>, u: &Unit) {
    if let (UnitKind::AudioFrame, Some(t), Some(tail)) = (u.kind, u.time, tails.get_mut(&u.pid)) {
        let end = t.saturating_add(i64::from(u.duration.unwrap_or(0)));
        tail.end = tail.end.max(Some(end));
    }
}

/// Instant au-dessous duquel l'unité en attente (`pts33`, h) ne peut pas tomber une fois
/// résolue, moins `MARGIN_TICKS` : minimum de `t_s(u) − MARGIN_TICKS` sur les segments publiés
/// de {h−1, h, h+1} (seuls candidats de la résolution) ; h non publié : `hi(dernier publié) −
/// MARGIN_TICKS`.
fn floor_of(view: &RefView<'_>, last_hi: i64, pts33: u64, h: u32) -> i64 {
    if view.find(h).is_none() {
        return last_hi.saturating_sub(MARGIN_TICKS);
    }
    [h.checked_sub(1), Some(h), h.checked_add(1)]
        .into_iter()
        .flatten()
        .filter_map(|s| view.find(s))
        .map(|s| t_of(s, pts33).saturating_sub(MARGIN_TICKS))
        .min()
        .unwrap_or(i64::MIN)
}

/// Borne de l'horizon par la lecture : une unité pas encore lue a un instant (PTS ou arrivée)
/// au moins égal à la valeur du dernier PCR reçu (T-STD ; valeur exacte, pas une extrapolation :
/// l'arrivée d'une unité lue plus loin dans la même base de temps ne lui est jamais inférieure,
/// même si le débit change). Elle sera rattachée au segment courant de la vidéo de référence ou
/// à son précédent : minimum de cet instant dans les segments publiés du dernier et de son
/// précédent. `hi(dernier publié) − MARGIN_TICKS` (comme une unité dont h n'est pas publié) si
/// un segment plus récent est ouvert mais pas publié, ou si l'horloge a vu un PCR à
/// discontinuité après le début du dernier segment publié (nouvelle base de temps, pas encore
/// dans un segment publié).
fn read_floor(view: &RefView<'_>, last: &Segment, clock: &PcrClock) -> Option<i64> {
    let (_, pcr) = clock.last?;
    if view.opened.iter().any(|&(o, _)| o > last.seg)
        || clock
            .discontinuity_at
            .is_some_and(|d| d > last.start_offset)
    {
        return Some(last.hi.saturating_sub(MARGIN_TICKS));
    }
    let pcr33 = u64::try_from(pcr.div_euclid(300).rem_euclid(1 << 33)).ok()?;
    [last.seg.checked_sub(1), Some(last.seg)]
        .into_iter()
        .flatten()
        .filter_map(|s| view.find(s))
        .map(|s| t_of(s, pcr33))
        .min()
}

/// Unités de toutes les pistes du fichier.
pub(crate) struct Units {
    /// PID → 1 + position dans `states` ; 0 : pas une piste suivie.
    slot: Vec<u16>,
    states: Vec<Option<TrackState>>,
    /// Pistes connues (une fois par PID) et rang de la prochaine unité.
    rows: BTreeMap<u16, (TrackRow, u64)>,
    programs: BTreeMap<u16, ProgramUnits>,
    clocks: BTreeMap<u16, PcrClock>,
    /// Pistes audio : fin de la dernière trame alignée (borne de l'horizon).
    tails: BTreeMap<u16, Tail>,
    fresh: Vec<Fresh>,
    peak: usize,
    /// Une file déborde, ou un lot prêt est plein.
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
            tails: BTreeMap::new(),
            fresh: Vec::new(),
            peak: 0,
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

    /// Programmes connus.
    pub(crate) fn programs(&self) -> Vec<u16> {
        self.programs.keys().copied().collect()
    }

    pub(crate) fn reference(&self, program: u16) -> Option<u16> {
        self.programs.get(&program).and_then(|p| p.reference)
    }

    /// Débit du programme (PCR).
    fn rate(&self, program: u16) -> Option<Rate> {
        let pcr = self.programs.get(&program)?.pcr_pid?;
        self.clocks.get(&pcr)?.rate
    }

    /// Plus grande longueur de file observée (au plus `MAX_PENDING_UNITS`).
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }

    /// Suit une nouvelle structure. `references` : vidéo de référence de chaque programme ;
    /// `is_video` : PID indexé comme vidéo ; `hint` : segment courant d'une vidéo. Rend les
    /// pistes nouvelles (une fois par PID).
    pub(crate) fn follow(
        &mut self,
        structure: &TsStructure,
        references: &[(u16, Option<u16>)],
        is_video: &dyn Fn(u16) -> bool,
        hint: &dyn Fn(u16) -> u32,
        sink: &mut dyn MessageSink,
    ) -> Vec<TrackRow> {
        for prog in &structure.programs {
            let p = self.programs.entry(prog.number).or_default();
            p.pcr_pid = prog.pcr_pid;
            let reference = references
                .iter()
                .find(|r| r.0 == prog.number)
                .and_then(|r| r.1);
            if p.reference != reference {
                // Autre vidéo de référence : les `seg_hint` en attente ne désignent plus ses
                // segments ; ces unités sont déclarées non alignées.
                let stale: Vec<Unit> = p.pending.drain(..).chain(p.spill.drain(..)).collect();
                p.ready.extend(stale);
                p.reference = reference;
            }
        }
        let mut wanted: Vec<(u16, u16, u8, StreamKind)> = Vec::new();
        for prog in &structure.programs {
            for es in &prog.streams {
                if !es.analysed && !is_video(es.pid) && wanted.iter().all(|w| w.0 != es.pid) {
                    wanted.push((es.pid, prog.number, es.stream_type, es.kind));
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
                let h = self.hint_of(s.program, hint);
                let mut fresh = std::mem::take(&mut self.fresh);
                s.finish(self.at, h, sink, &mut fresh);
                self.emit(s.pid, s.program, &mut fresh);
                self.fresh = fresh;
            }
        }
        let mut new_rows = Vec::new();
        for (pid, program, stream_type, kind) in wanted {
            let Some(slot) = self.slot.get_mut(usize::from(pid)) else {
                continue;
            };
            if *slot != 0 {
                continue;
            }
            // PID qui revient : sa piste d'origine (programme, nature, rangs) continue.
            let (row, decided) = if let Some((row, _)) = self.rows.get(&pid) {
                (row.clone(), true)
            } else {
                let kind = track_kind(kind);
                let unit = unit_kind(kind, stream_type);
                let row = TrackRow {
                    pid,
                    program,
                    stream_type,
                    kind,
                    unit: unit.unwrap_or(UnitKind::Pes),
                };
                self.rows.insert(pid, (row.clone(), 0));
                new_rows.push(row.clone());
                (row, unit.is_some())
            };
            // Place libérée par une piste retirée (PMT qui change souvent : `states` borné par
            // le nombre de PID suivis à la fois).
            let state = Some(TrackState::new(&row, decided));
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

    fn hint_of(&self, program: u16, hint: &dyn Fn(u16) -> u32) -> u32 {
        self.reference(program).map_or(0, hint)
    }

    /// Piste suivie du PID `pid` : (position, programme).
    pub(crate) fn track_of(&self, pid: u16) -> Option<(usize, u16)> {
        let i = usize::from(*self.slot.get(usize::from(pid))?).checked_sub(1)?;
        Some((i, self.states.get(i)?.as_ref()?.program))
    }

    /// Paquet de la piste `i` ; `hint` : segment courant de la vidéo de référence. Rend la piste
    /// mise à jour quand l'unité d'une piste de données vient d'être décidée.
    pub(crate) fn push(
        &mut self,
        i: usize,
        pkt: &ScannedPacket<'_>,
        hint: u32,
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
        state.push(pkt, clock, hint, sink, &mut fresh);
        let (pid, program) = (state.pid, state.program);
        self.emit(pid, program, &mut fresh);
        self.fresh = fresh;
        let unit = decided?;
        let (row, _) = self.rows.get_mut(&pid)?;
        row.unit = unit;
        Some(row.clone())
    }

    /// Fin du flux : dernières trames et PES de chaque piste.
    pub(crate) fn finish(&mut self, hint: &dyn Fn(u16) -> u32, sink: &mut dyn MessageSink) {
        for i in 0..self.states.len() {
            let Some(mut s) = self.states[i].take() else {
                continue;
            };
            let h = self.hint_of(s.program, hint);
            let mut fresh = std::mem::take(&mut self.fresh);
            s.finish(self.at, h, sink, &mut fresh);
            self.emit(s.pid, s.program, &mut fresh);
            self.fresh = fresh;
            self.states[i] = Some(s);
        }
    }

    /// Range les unités extraites : rang, puis file du programme, ou prêtes sans attente
    /// (programme sans vidéo de référence, unité sans instant).
    fn emit(&mut self, pid: u16, program: u16, fresh: &mut Vec<Fresh>) {
        if fresh.is_empty() {
            return;
        }
        let Some((_, next)) = self.rows.get_mut(&pid) else {
            fresh.clear();
            return;
        };
        let p = self.programs.entry(program).or_default();
        for f in fresh.drain(..) {
            if f.kind == UnitKind::AudioFrame {
                let tail = self.tails.entry(pid).or_insert(Tail {
                    program,
                    end: None,
                    offset: f.offset,
                });
                // Seule une trame placée prouve que la piste avance : une piste qui ne produit
                // plus que des trames non placées finit jugée muette.
                if f.pts33.is_some() {
                    tail.offset = f.offset;
                }
            }
            let has_ref = p.reference.is_some();
            let unit = Unit {
                pid,
                seq: *next,
                offset: f.offset,
                size: u32::try_from(f.size).unwrap_or(u32::MAX),
                kind: f.kind,
                time_kind: f.time_kind,
                pts33: f.pts33,
                duration: f.duration,
                time: None,
                seg: None,
                seg_hint: if has_ref { f.hint } else { 0 },
                damaged: f.damaged,
            };
            *next += 1;
            if has_ref && unit.pts33.is_some() {
                // File pleine : la plus ancienne sort (résolue de force au drainage suivant).
                if p.pending.len() >= MAX_PENDING_UNITS
                    && let Some(old) = p.pending.pop_front()
                {
                    p.spill.push(old);
                }
                p.pending.push_back(unit);
                self.peak = self.peak.max(p.pending.len());
            } else {
                p.ready.push(unit);
            }
        }
        self.dirty |= !p.spill.is_empty() || p.ready.len() >= MAX_BATCH_ROWS;
    }

    /// Des files débordent ou des lots prêts sont pleins (voir [`Units::overflow`]).
    pub(crate) fn dirty(&self) -> bool {
        self.dirty
    }

    /// Programmes dont la file a débordé.
    pub(crate) fn overflowing(&self) -> Vec<u16> {
        self.programs
            .iter()
            .filter(|(_, p)| !p.spill.is_empty())
            .map(|(&n, _)| n)
            .collect()
    }

    /// Débordement : les unités sorties de la file, puis les plus anciennes jusqu'à `DRAIN_TO`
    /// (un seul passage pour plusieurs milliers d'unités), résolues de force.
    pub(crate) fn overflow(&mut self, program: u16, view: &RefView<'_>) {
        let rate = self.rate(program);
        let Some(p) = self.programs.get_mut(&program) else {
            return;
        };
        let excess = p.pending.len().saturating_sub(DRAIN_TO);
        let out: Vec<Unit> = p.spill.drain(..).chain(p.pending.drain(..excess)).collect();
        for mut u in out {
            if let Outcome::Done(Some((t, s))) = resolve(&u, rate, view, true) {
                u.time = Some(t);
                u.seg = Some(s);
                note_tail(&mut self.tails, &u);
            }
            p.ready.push(u);
        }
    }

    /// Lots prêts pleins, à envoyer tout de suite (programme, unités).
    pub(crate) fn take_full(&mut self) -> Vec<(u16, Vec<Unit>)> {
        let mut out = Vec::new();
        for (&n, p) in &mut self.programs {
            if p.ready.len() >= MAX_BATCH_ROWS {
                out.push((n, std::mem::take(&mut p.ready)));
            }
        }
        out
    }

    /// Fin d'un traitement de débordement.
    pub(crate) fn settle(&mut self) {
        self.dirty = false;
    }

    /// Résout ce qui peut l'être dans la file du programme ; rend les unités prêtes et l'horizon
    /// s'il a avancé.
    pub(crate) fn resolve(&mut self, program: u16, view: &RefView<'_>) -> (Vec<Unit>, Option<i64>) {
        let rate = self.rate(program);
        // Unités pas encore lues (toutes pistes) : T-STD, leur instant (PTS ou arrivée) n'est
        // jamais avant la valeur du dernier PCR reçu.
        let clock = if view.finished {
            None
        } else {
            self.programs
                .get(&program)
                .and_then(|p| p.pcr_pid)
                .and_then(|pcr| self.clocks.get(&pcr))
                .copied()
        };
        // PES encore ouverts et sections en cours d'assemblage du programme : ils bornent
        // l'horizon.
        let open: Vec<(u64, u32)> = self
            .states
            .iter()
            .flatten()
            .filter(|s| s.program == program)
            .filter_map(TrackState::open)
            .collect();
        let Some(p) = self.programs.get_mut(&program) else {
            return (Vec::new(), None);
        };
        let mut keep = VecDeque::with_capacity(p.pending.len());
        for mut u in p.pending.drain(..) {
            match resolve(&u, rate, view, false) {
                Outcome::Wait => keep.push_back(u),
                Outcome::Done(r) => {
                    if let Some((t, s)) = r {
                        u.time = Some(t);
                        u.seg = Some(s);
                        note_tail(&mut self.tails, &u);
                    }
                    p.ready.push(u);
                }
            }
        }
        p.pending = keep;
        let waiting = p
            .pending
            .iter()
            .filter_map(|u| Some((u.pts33?, u.seg_hint)))
            .chain(open);
        // Pistes audio pas encore lues jusque-là (audio en retard sur la vidéo publiée) : pas
        // au-delà de la fin de leur dernière trame alignée, sauf piste muette (aucune trame
        // placée) depuis plus de 2 × MARGIN_TICKS de lecture, jugé en octets au débit maximal
        // sans débit connu ; plus aucune borne une fois tout lu.
        let tails: Vec<i64> = if view.finished {
            Vec::new()
        } else {
            self.tails
                .values()
                .filter(|t| t.program == program)
                .filter(|t| {
                    let read = view.position.saturating_sub(t.offset);
                    match rate {
                        Some(r) => r.ticks90(read) <= 2 * MARGIN_TICKS,
                        None => read <= SILENT_BYTES,
                    }
                })
                .filter_map(|t| t.end)
                .collect()
        };
        let horizon = view.segs.last().map(|last| {
            waiting
                .map(|(pts, h)| floor_of(view, last.hi, pts, h))
                .chain(tails)
                .chain(clock.and_then(|c| read_floor(view, last, &c)))
                .fold(last.hi, i64::min)
        });
        let advanced = match (horizon, p.horizon) {
            (Some(h), Some(old)) if h <= old => None,
            (h, _) => h,
        };
        if advanced.is_some() {
            p.horizon = advanced;
        }
        (std::mem::take(&mut p.ready), advanced)
    }
}

#[cfg(test)]
#[allow(clippy::cast_sign_loss)]
mod tests {
    use super::*;

    fn seg(seg: u32, start_offset: u64, raw: u64, anchor: i64, lo: i64, hi: i64) -> Segment {
        Segment {
            seg,
            first_decode_idx: 0,
            start_offset,
            anchor_raw33: raw,
            anchor,
            lo,
            hi,
            last_offset: u64::MAX,
        }
    }

    fn unit(pts33: u64, offset: u64, hint: u32) -> Unit {
        Unit {
            pid: 0x101,
            seq: 0,
            offset,
            size: 384,
            kind: UnitKind::AudioFrame,
            time_kind: TimeKind::Pts,
            pts33: Some(pts33),
            duration: Some(2160),
            time: None,
            seg: None,
            seg_hint: hint,
            damaged: false,
        }
    }

    /// 1 octet = 1 tick de 90 kHz.
    const RATE: Rate = Rate {
        ticks: 300,
        bytes: 1,
    };

    fn view<'a>(segs: &'a [Segment], opened: &'a [(u32, u64)], finished: bool) -> RefView<'a> {
        RefView {
            segs,
            opened,
            finished,
            position: 10_000_000,
            video_at: 10_000_000,
        }
    }

    /// Deux segments bout à bout de 4 s qui couvrent les mêmes PTS bruts (recul de 4 s) : le
    /// changement est à l'offset 360 000 (4 s à 1 octet par tick).
    fn back_to_back() -> [Segment; 2] {
        [
            seg(0, 0, 90_000, 90_000, 90_000, 446_400),
            seg(1, 360_000, 90_000, 450_000, 450_000, 806_400),
        ]
    }

    #[test]
    fn far_from_a_change_the_hint_is_kept() {
        let segs = back_to_back();
        let v = view(&segs, &[], true);
        // Unité de h = 0 à 1 s du début, loin du changement.
        assert_eq!(
            resolve(&unit(180_000, 90_000, 0), Some(RATE), &v, false),
            Outcome::Done(Some((180_000, 0)))
        );
        // h = 1, à 2,5 s après le changement.
        assert_eq!(
            resolve(&unit(315_000, 585_000, 1), Some(RATE), &v, false),
            Outcome::Done(Some((675_000, 1)))
        );
    }

    #[test]
    fn near_a_change_overlapping_segments_are_ambiguous() {
        let segs = back_to_back();
        let v = view(&segs, &[], true);
        // 1 s avant le changement : PTS valable dans les deux segments.
        assert_eq!(
            resolve(&unit(400_000, 270_000, 0), Some(RATE), &v, false),
            Outcome::Done(None)
        );
        // Juste après : de même.
        assert_eq!(
            resolve(&unit(100_000, 361_000, 1), Some(RATE), &v, false),
            Outcome::Done(None)
        );
    }

    #[test]
    fn near_a_change_a_single_candidate_is_kept() {
        // Discontinuité qui saute de 10 s en avant : aucun recouvrement.
        let segs = [
            seg(0, 0, 90_000, 90_000, 90_000, 446_400),
            seg(1, 360_000, 1_350_000, 450_000, 450_000, 806_400),
        ];
        let v = view(&segs, &[], true);
        assert_eq!(
            resolve(&unit(400_000, 359_000, 1), Some(RATE), &v, false),
            Outcome::Done(Some((400_000, 0)))
        );
        assert_eq!(
            resolve(&unit(1_400_000, 359_000, 0), Some(RATE), &v, false),
            Outcome::Done(Some((500_000, 1)))
        );
    }

    #[test]
    fn without_rate_a_change_is_assumed_near() {
        let segs = back_to_back();
        let v = view(&segs, &[], true);
        assert_eq!(
            resolve(&unit(180_000, 90_000, 0), None, &v, false),
            Outcome::Done(None)
        );
        // Un seul segment : aucun changement, h retenu.
        let one = [segs[0]];
        let v = view(&one, &[], true);
        assert_eq!(
            resolve(&unit(180_000, 90_000, 0), None, &v, false),
            Outcome::Done(Some((180_000, 0)))
        );
    }

    #[test]
    fn units_wait_for_their_segment_and_the_margin() {
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 446_400)];
        let mut v = view(&segs, &[], false);
        // h non publié.
        assert_eq!(
            resolve(&unit(100_000, 1_000, 1), Some(RATE), &v, false),
            Outcome::Wait
        );
        assert_eq!(
            resolve(&unit(100_000, 1_000, 1), Some(RATE), &v, true),
            Outcome::Done(None)
        );
        // hi(h) < t + MARGIN : attente ; à MARGIN exactement : résolue.
        let at = 446_400 - MARGIN_TICKS;
        assert_eq!(
            resolve(&unit(at as u64 + 1, 1_000, 0), Some(RATE), &v, false),
            Outcome::Wait
        );
        assert_eq!(
            resolve(&unit(at as u64, 1_000, 0), Some(RATE), &v, false),
            Outcome::Done(Some((at, 0)))
        );
        // Lecture pas encore à MARGIN au-delà de l'unité : attente.
        v.video_at = 1_000 + MARGIN_TICKS as u64 - 1;
        assert_eq!(
            resolve(&unit(at as u64, 1_000, 0), Some(RATE), &v, false),
            Outcome::Wait
        );
        // Dernier segment ouvert : pas de borne haute ; fini : hi + MARGIN.
        let v = view(&segs, &[], false);
        assert!(v.fits(&segs[0], 10_000_000));
        let v = view(&segs, &[], true);
        assert!(v.fits(&segs[0], 446_400 + MARGIN_TICKS));
        assert!(!v.fits(&segs[0], 446_400 + MARGIN_TICKS + 1));
        assert!(!v.fits(&segs[0], 90_000 - MARGIN_TICKS - 1));
        // Segment suivant ouvert (non publié) : la borne haute revient.
        let v = view(&segs, &[(1, 500_000)], false);
        assert!(!v.fits(&segs[0], 446_400 + MARGIN_TICKS + 1));
        assert_eq!(v.change_at(1), Some(500_000));
        assert_eq!(v.change_at(0), None);
    }

    #[test]
    fn opened_segment_makes_nearby_units_ambiguous() {
        // h+1 ouvert par l'indexeur mais pas publié : la proximité se juge sur son offset.
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 2_000_000)];
        let v = view(&segs, &[(1, 360_000)], false);
        // Près du changement : attente de la publication de h+1 (ou de la fin).
        assert_eq!(
            resolve(&unit(400_000, 350_000, 0), Some(RATE), &v, false),
            Outcome::Wait
        );
        assert_eq!(
            resolve(&unit(400_000, 350_000, 0), Some(RATE), &v, true),
            Outcome::Done(Some((400_000, 0)))
        );
        // Loin du changement : h retenu sans attendre.
        assert_eq!(
            resolve(&unit(400_000, 100_000, 0), Some(RATE), &v, false),
            Outcome::Done(Some((400_000, 0)))
        );
        // Hors de [lo − M, hi + M] de h (h+1 ouvert : borne haute) : non alignée.
        let v = view(&segs, &[(1, 9_000_000)], true);
        assert_eq!(
            resolve(&unit(2_300_000, 100_000, 0), Some(RATE), &v, false),
            Outcome::Done(None)
        );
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
    fn forced_resolution_is_bounded_like_the_end() {
        // Dernier segment publié, indexation en cours : sans borne haute pour une résolution
        // normale ; une sortie forcée est bornée à hi + MARGIN_TICKS, comme en fin de fichier.
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 446_400)];
        let v = view(&segs, &[], false);
        let far = unit(446_400 + MARGIN_TICKS as u64 + 1_000, 1_000, 0);
        assert_eq!(resolve(&far, Some(RATE), &v, true), Outcome::Done(None));
        let fin = view(&segs, &[], true);
        assert_eq!(resolve(&far, Some(RATE), &fin, false), Outcome::Done(None));
        let near = unit(446_400, 1_000, 0);
        assert_eq!(
            resolve(&near, Some(RATE), &v, true),
            resolve(&near, Some(RATE), &fin, false)
        );
    }

    /// Important 1 : épissure dont le recul de PTS dépasse l'étendue de h. Une trame de l'ancien
    /// programme lue après le RAP du nouveau (`seg_hint = h`) finit dans h−1 : aucun horizon
    /// publié avant sa résolution ne la dépasse.
    #[test]
    fn horizon_never_passes_a_unit_that_ends_in_the_previous_segment() {
        // h−1 : 10 s (PTS bruts 90 000 → 990 000), puis recul de 10 s ; h : 3 s.
        let s0 = seg(0, 0, 90_000, 90_000, 90_000, 990_000);
        let s1 = seg(1, 5_000_000, 90_000, 993_600, 993_600, 1_263_600);
        let mut units = Units::new();
        units.programs.insert(
            1,
            ProgramUnits {
                reference: Some(0x100),
                ..ProgramUnits::default()
            },
        );
        // Trame de la fin de l'ancien programme (PTS brut 985 000), lue juste après le RAP.
        let late = unit(985_000, 5_010_000, 1);
        units.programs.get_mut(&1).unwrap().pending.push_back(late);
        let mut horizons = Vec::new();
        // Publications successives, la lecture avance (non fini) : t_h(u) est 10 s après
        // lo(h), au-delà de hi(h) + MARGIN_TICKS : l'unité attend.
        let segs = [s0, s1];
        for at in [5_400_000, 7_000_000] {
            let mut v = view(&segs, &[], false);
            (v.position, v.video_at) = (at, at);
            let (ready, h) = units.resolve(1, &v);
            assert_eq!(ready, []);
            horizons.extend(h);
        }
        // Fin : la trame est rattachée à h−1, à son instant d'origine.
        let (ready, _) = units.resolve(1, &view(&segs, &[], true));
        assert_eq!(ready.len(), 1);
        assert_eq!((ready[0].time, ready[0].seg), (Some(985_000), Some(0)));
        let final_time = ready[0].time.unwrap();
        // Les horizons publiés tant qu'elle attendait : sous son instant final, à la marge près.
        assert_eq!(horizons.len(), 1, "{horizons:?}");
        for h in &horizons {
            assert!(*h <= final_time - MARGIN_TICKS, "{h} > {final_time}");
        }
        // h non publié : borné par hi(dernier publié) − MARGIN_TICKS.
        let mut units = Units::new();
        units.programs.insert(
            1,
            ProgramUnits {
                reference: Some(0x100),
                ..ProgramUnits::default()
            },
        );
        units
            .programs
            .get_mut(&1)
            .unwrap()
            .pending
            .push_back(unit(985_000, 9_000_000, 2));
        let segs = [s0, s1];
        assert_eq!(
            units.resolve(1, &view(&segs, &[], false)).1,
            Some(1_263_600 - MARGIN_TICKS)
        );
    }

    #[test]
    fn full_queue_never_exceeds_its_bound() {
        let mut units = Units::new();
        units.rows.insert(
            0x101,
            (
                TrackRow {
                    pid: 0x101,
                    program: 1,
                    stream_type: 0x03,
                    kind: TrackKind::Audio(Some(AudioCodec::MpegAudio)),
                    unit: UnitKind::AudioFrame,
                },
                0,
            ),
        );
        units.programs.insert(
            1,
            ProgramUnits {
                reference: Some(0x100),
                ..ProgramUnits::default()
            },
        );
        let fresh = Fresh {
            offset: 0,
            size: 96,
            kind: UnitKind::AudioFrame,
            time_kind: TimeKind::Pts,
            pts33: Some(0),
            duration: Some(2160),
            damaged: false,
            hint: 0,
        };
        let mut batch = vec![fresh; MAX_PENDING_UNITS + 10];
        units.emit(0x101, 1, &mut batch);
        assert_eq!(units.peak(), MAX_PENDING_UNITS);
        assert!(units.dirty());
        assert_eq!(units.overflowing(), [1]);
        let segs: [Segment; 0] = [];
        units.overflow(1, &view(&segs, &[], false));
        let p = &units.programs[&1];
        assert_eq!((p.pending.len(), p.spill.len()), (DRAIN_TO, 0));
        assert_eq!(p.ready.len(), MAX_PENDING_UNITS + 10 - DRAIN_TO);
        assert!(p.ready.iter().all(|u| u.time.is_none()));
        // Rangs des sorties : les plus anciennes d'abord.
        assert_eq!(p.ready[0].seq, 0);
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

    #[test]
    fn horizon_never_moves_back() {
        let mut units = Units::new();
        units.programs.insert(
            1,
            ProgramUnits {
                reference: Some(0x100),
                ..ProgramUnits::default()
            },
        );
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 1_000_000)];
        let v = view(&segs, &[], false);
        assert_eq!(units.resolve(1, &v).1, Some(1_000_000));
        // Unité en attente qui tirerait l'horizon en arrière : il ne recule pas.
        units
            .programs
            .get_mut(&1)
            .unwrap()
            .pending
            .push_back(unit(900_000, 9_999_000, 0));
        let (ready, h) = units.resolve(1, &v);
        assert_eq!(ready, []);
        assert_eq!(h, None);
        // Il avance de nouveau quand le segment grandit et l'unité part.
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 1_200_000)];
        let mut v = view(&segs, &[], false);
        v.position = 20_000_000;
        v.video_at = 20_000_000;
        let (ready, h) = units.resolve(1, &v);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].time, Some(900_000));
        assert_eq!(h, Some(1_200_000));
        assert_eq!(units.resolve(2, &v), (Vec::new(), None));
    }

    /// Programme 1 (vidéo 0x100, PCR `pcr`) et piste audio 0x101 connue.
    fn audio_program(pcr: Option<u16>) -> Units {
        let mut units = Units::new();
        units.programs.insert(
            1,
            ProgramUnits {
                reference: Some(0x100),
                pcr_pid: pcr,
                ..ProgramUnits::default()
            },
        );
        units.rows.insert(
            0x101,
            (
                TrackRow {
                    pid: 0x101,
                    program: 1,
                    stream_type: 0x03,
                    kind: TrackKind::Audio(Some(AudioCodec::MpegAudio)),
                    unit: UnitKind::AudioFrame,
                },
                0,
            ),
        );
        units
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
            damaged: false,
            hint: 0,
        }
    }

    #[test]
    fn without_rate_silence_is_judged_in_bytes() {
        // Sans PCR (aucun débit) : une piste audio dont rien n'est lu depuis plus de
        // SILENT_BYTES ne borne plus l'horizon ; chaque borne avec son voisin.
        let mut units = audio_program(None);
        units.tails.insert(
            0x101,
            Tail {
                program: 1,
                end: Some(500_000),
                offset: 1_000,
            },
        );
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 1_000_000)];
        let mut v = view(&segs, &[], false);
        v.position = 1_000 + SILENT_BYTES;
        assert_eq!(units.resolve(1, &v).1, Some(500_000));
        v.position = 1_000 + SILENT_BYTES + 1;
        assert_eq!(units.resolve(1, &v).1, Some(1_000_000));
        assert_eq!(SILENT_BYTES, 4 * 270_000_000 / 8);
    }

    #[test]
    fn unplaced_frames_do_not_refresh_the_tail() {
        // Débit connu (1 octet = 1 tick) : une piste qui ne produit plus que des trames non
        // placées est jugée muette après 2 × MARGIN_TICKS de lecture.
        let mut units = audio_program(Some(0x100));
        units.clocks.insert(
            0x100,
            PcrClock {
                prev: None,
                last: None,
                rate: Some(RATE),
                discontinuity_at: None,
            },
        );
        let mut f = vec![fresh(1_000, Some(90_000))];
        units.emit(0x101, 1, &mut f);
        assert_eq!(units.tails[&0x101].offset, 1_000);
        let mut f = vec![fresh(2_000, None), fresh(3_000, None)];
        units.emit(0x101, 1, &mut f);
        assert_eq!(
            units.tails[&0x101].offset, 1_000,
            "non placées : traîne inchangée"
        );
        units.tails.get_mut(&0x101).unwrap().end = Some(500_000);
        // L'unité placée en attente est résolue (lecture loin devant) ; seules les non placées
        // suivent, déjà prêtes.
        let segs = [seg(0, 0, 90_000, 90_000, 90_000, 1_000_000)];
        let mut v = view(&segs, &[], false);
        v.position = 1_000 + 2 * MARGIN_TICKS as u64;
        v.video_at = v.position;
        let (ready, h) = units.resolve(1, &v);
        assert_eq!(ready.len(), 3);
        assert_eq!(h, Some(500_000));
        v.position += 1;
        assert_eq!(units.resolve(1, &v).1, Some(1_000_000));
    }

    /// Horloge de PCR : `prev`, `last` (offset, instant en ticks de 90 kHz), discontinuité.
    fn clock(
        prev: Option<(u64, i64)>,
        last: (u64, i64),
        discontinuity_at: Option<u64>,
    ) -> PcrClock {
        let mut c = PcrClock {
            prev: prev.map(|(o, t)| (o, t * 300)),
            last: Some((last.0, last.1 * 300)),
            rate: None,
            discontinuity_at,
        };
        if let Some((o0, t0)) = prev {
            c.rate = Some(Rate {
                ticks: u128::try_from((last.1 - t0) * 300).unwrap(),
                bytes: u128::from(last.0 - o0),
            });
        }
        c
    }

    fn with_clock(c: PcrClock) -> Units {
        let mut units = audio_program(Some(0x100));
        units.clocks.insert(0x100, c);
        units
    }

    #[test]
    fn last_pcr_bounds_the_horizon() {
        // Dernier PCR à 10 000 (90 kHz) ; segment 0 : PTS brut = PTS de l'index. File vide,
        // aucune traîne : seule la lecture borne, par la valeur du PCR, quelle que soit la
        // position.
        let c = clock(Some((0, 0)), (10_000, 10_000), None);
        let segs = [seg(0, 0, 0, 0, 0, 1_000_000)];
        for position in [10_000, 10_001, 5_000_000] {
            let mut v = view(&segs, &[], false);
            v.position = position;
            assert_eq!(with_clock(c).resolve(1, &v).1, Some(10_000), "{position}");
        }
        // PCR au-delà de `hi` : `hi` borne.
        let far = clock(Some((0, 0)), (10_000, 2_000_000), None);
        assert_eq!(
            with_clock(far).resolve(1, &view(&segs, &[], false)).1,
            Some(1_000_000)
        );
        // Segment suivant ouvert, pas publié : hi − MARGIN_TICKS.
        assert_eq!(
            with_clock(far)
                .resolve(1, &view(&segs, &[(1, 4_000_000)], false))
                .1,
            Some(1_000_000 - MARGIN_TICKS)
        );
        // Fin d'indexation : plus de borne de lecture.
        assert_eq!(
            with_clock(c).resolve(1, &view(&segs, &[], true)).1,
            Some(1_000_000)
        );
        // Sans PCR : aucune borne de lecture.
        assert_eq!(
            audio_program(None).resolve(1, &view(&segs, &[], false)).1,
            Some(1_000_000)
        );
        // Deux segments : minimum sur le dernier et son précédent.
        let segs = [
            seg(0, 0, 0, 0, 0, 1_000_000),
            seg(1, 2_000, 0, 1_003_600, 1_003_600, 2_000_000),
        ];
        assert_eq!(
            with_clock(c).resolve(1, &view(&segs, &[], false)).1,
            Some(10_000)
        );
    }

    #[test]
    fn rate_change_never_lets_the_horizon_pass_a_later_unit() {
        // N2 : PCR toutes les 100 ms à 1 tick par octet, puis le débit est multiplié par 4. Juste
        // avant le PCR suivant, l'arrivée extrapolée de la position (44 999) dépasse de 300 ms
        // celle d'une unité lue après ce PCR (~18 000) ; la borne par la valeur du dernier PCR
        // (9 000) ne la dépasse jamais.
        let mut c = clock(Some((0, 0)), (9_000, 9_000), None);
        assert_eq!(c.arrival(44_999), Some(44_999));
        let segs = [seg(0, 0, 0, 0, 0, 1_000_000)];
        let mut v = view(&segs, &[], false);
        v.position = 44_999;
        let h = with_clock(c).resolve(1, &v).1.unwrap();
        assert_eq!(h, 9_000);
        c.see(45_000, 18_000 * 300, false);
        let later = i64::try_from(c.arrival(45_100).unwrap()).unwrap();
        assert!((18_000..18_100).contains(&later), "{later}");
        assert!(h <= later);
    }

    #[test]
    fn pcr_discontinuity_after_the_last_segment_holds_the_horizon() {
        // N3 : PCR à discontinuité vu après le début du dernier segment publié (offset 5 000) :
        // la nouvelle base n'a pas de segment publié, hi − MARGIN_TICKS ; voisin : discontinuité
        // au début du segment (ou avant), borne par la valeur du PCR.
        let segs = [seg(0, 5_000, 0, 0, 0, 1_000_000)];
        let v = view(&segs, &[], false);
        let after = clock(None, (9_000, 10_000), Some(5_001));
        assert_eq!(
            with_clock(after).resolve(1, &v).1,
            Some(1_000_000 - MARGIN_TICKS)
        );
        let at_start = clock(None, (9_000, 10_000), Some(5_000));
        assert_eq!(with_clock(at_start).resolve(1, &v).1, Some(10_000));
        let mut c = PcrClock::default();
        c.see(5_001, 10_000 * 300, true);
        assert_eq!(c.discontinuity_at, Some(5_001));
        c.see(6_000, 10_100 * 300, false);
        assert_eq!(c.discontinuity_at, Some(5_001));
    }
}
