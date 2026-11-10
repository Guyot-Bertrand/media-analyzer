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
//!   section entière), instant d'arrivée ; `damaged` si son CRC est faux.
//! - **Instant d'arrivée** (§10.3) : à partir des deux derniers PCR (o0, c0), (o1, c1) du PID de
//!   PCR du programme, `c = c1 + (offset − o1) × (c1 − c0) / (o1 − o0)` si o1 > o0 et c1 > c0,
//!   sinon c1 ; `pts33 = (c / 300) mod 2^33`. Aucun PCR vu : `TimeKind::None`.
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
//!   (et, PCR connu, l'indexation est à plus de `MARGIN_TICKS` d'arrivée au-delà de l'unité,
//!   pour qu'un changement de segment proche soit déjà vu), ou l'indexation est finie, ou la
//!   file dépasse [`MAX_PENDING_UNITS`] (les plus anciennes d'abord ; h non publié : non
//!   alignée) ;
//! - **C15** : h est retenu si `fits(h, u)` et si l'unité n'est pas à moins de `MARGIN_TICKS`
//!   (distance en octets convertie par le débit du PCR) d'un changement de segment réellement
//!   présent dans le fichier (début de h s'il a un prédécesseur, début de h+1 s'il existe) ;
//!   près d'un changement, `C = {s ∈ {h−1, h, h+1} publié | fits(s, u)}` : |C| = 1 ⇒ ce
//!   segment, sinon **non alignée** (`time = None`, jamais rattachée au hasard). Sans débit
//!   connu, la proximité d'un changement existant est supposée ;
//! - programme sans vidéo de référence, ou `pts33 = None` : `time = None` sans attente ;
//! - horizon du programme : `min(hi(dernier segment publié), t_h(u) − MARGIN_TICKS des unités en
//!   attente (et PES ouverts) dont h est publié)`, envoyé avec les unités ; il ne recule jamais.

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
    fn see(&mut self, offset: u64, pcr: i64) {
        self.prev = self.last;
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
}

impl SectionUnits {
    fn push(
        &mut self,
        pkt: &ScannedPacket<'_>,
        clock: Option<&PcrClock>,
        hint: u32,
        sink: &mut dyn MessageSink,
        out: &mut Vec<Fresh>,
    ) {
        self.asm.push(pkt, &mut self.done, sink);
        for s in self.done.drain(..) {
            let (pts33, time_kind) = arrival(clock, s.offset);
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
            (_, UnitKind::Section) => Extractor::Section(SectionUnits {
                asm: SectionAssembler::new(row.pid),
                done: Vec::new(),
            }),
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
            self.ex = Extractor::Section(SectionUnits {
                asm: SectionAssembler::new(self.pid),
                done: Vec::new(),
            });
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

    /// PES en cours (unité pas encore rendue), pour l'horizon.
    fn open(&self) -> Option<&Fresh> {
        match &self.ex {
            Extractor::Pes(PesUnits { open: Some(o), .. }) => Some(&o.unit),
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
        rate.is_none_or(|r| r.ticks90(view.position.saturating_sub(u.offset)) >= MARGIN_TICKS);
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
    pending: VecDeque<Unit>,
    /// Unités résolues, à envoyer.
    ready: Vec<Unit>,
    /// Dernier horizon envoyé.
    horizon: Option<i64>,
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
            fresh: Vec::new(),
            peak: 0,
            dirty: false,
            at: 0,
        }
    }

    /// PCR vu sur `pid` (27 MHz, déroulé).
    pub(crate) fn see_pcr(&mut self, pid: u16, offset: u64, pcr: i64) {
        self.clocks.entry(pid).or_default().see(offset, pcr);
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

    /// Plus grande longueur de file observée (après les débordements).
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
            p.reference = references
                .iter()
                .find(|r| r.0 == prog.number)
                .and_then(|r| r.1);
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
                p.pending.push_back(unit);
            } else {
                p.ready.push(unit);
            }
        }
        self.dirty |= p.pending.len() > MAX_PENDING_UNITS || p.ready.len() >= MAX_BATCH_ROWS;
    }

    /// Des files débordent ou des lots prêts sont pleins (voir [`Units::overflow`]).
    pub(crate) fn dirty(&self) -> bool {
        self.dirty
    }

    /// Programmes dont la file déborde.
    pub(crate) fn overflowing(&self) -> Vec<u16> {
        self.programs
            .iter()
            .filter(|(_, p)| p.pending.len() > MAX_PENDING_UNITS)
            .map(|(&n, _)| n)
            .collect()
    }

    /// Sort les plus anciennes unités de la file du programme (débordement) jusqu'à
    /// `DRAIN_TO`, résolues de force.
    pub(crate) fn overflow(&mut self, program: u16, view: &RefView<'_>) {
        let rate = self.rate(program);
        let Some(p) = self.programs.get_mut(&program) else {
            return;
        };
        while p.pending.len() > DRAIN_TO {
            let Some(mut u) = p.pending.pop_front() else {
                break;
            };
            if let Outcome::Done(Some((t, s))) = resolve(&u, rate, view, true) {
                u.time = Some(t);
                u.seg = Some(s);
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

    /// Fin d'un traitement de débordement : pic de la file relevé.
    pub(crate) fn settle(&mut self) {
        self.dirty = false;
        for p in self.programs.values() {
            self.peak = self.peak.max(p.pending.len());
        }
    }

    /// Résout ce qui peut l'être dans la file du programme ; rend les unités prêtes et l'horizon
    /// s'il a avancé.
    pub(crate) fn resolve(&mut self, program: u16, view: &RefView<'_>) -> (Vec<Unit>, Option<i64>) {
        let rate = self.rate(program);
        // PES encore ouverts du programme : ils bornent l'horizon.
        let open: Vec<(u64, u32)> = self
            .states
            .iter()
            .flatten()
            .filter(|s| s.program == program)
            .filter_map(TrackState::open)
            .filter_map(|f| Some((f.pts33?, f.hint)))
            .collect();
        let Some(p) = self.programs.get_mut(&program) else {
            return (Vec::new(), None);
        };
        self.peak = self.peak.max(p.pending.len());
        let mut keep = VecDeque::with_capacity(p.pending.len());
        for mut u in p.pending.drain(..) {
            match resolve(&u, rate, view, false) {
                Outcome::Wait => keep.push_back(u),
                Outcome::Done(r) => {
                    if let Some((t, s)) = r {
                        u.time = Some(t);
                        u.seg = Some(s);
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
        let horizon = view.segs.last().map(|last| {
            waiting
                .filter_map(|(pts, h)| view.find(h).map(|s| t_of(s, pts) - MARGIN_TICKS))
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
        v.position = 1_000 + MARGIN_TICKS as u64 - 1;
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
        c.see(1_000, 300 * 90_000);
        assert_eq!(c.arrival(5_000), Some(90_000));
        c.see(2_000, 300 * 91_000);
        assert_eq!(c.arrival(3_000), Some(92_000));
        assert_eq!(c.arrival(1_500), Some(90_500));
        assert_eq!(c.rate.unwrap().ticks90(1_000), 1_000);
        // PCR qui recule (discontinuité) : c1 seul, débit gardé.
        c.see(3_000, 300 * 10);
        assert_eq!(c.arrival(9_000), Some(10));
        assert_eq!(c.rate.unwrap().ticks90(2_000), 2_000);
        // Bouclage 33 bits de l'instant rendu.
        let mut c = PcrClock::default();
        c.see(0, 300 * ((1 << 33) + 5));
        assert_eq!(c.arrival(0), Some(5));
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
        let (ready, h) = units.resolve(1, &v);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].time, Some(900_000));
        assert_eq!(h, Some(1_200_000));
        assert_eq!(units.resolve(2, &v), (Vec::new(), None));
    }
}
