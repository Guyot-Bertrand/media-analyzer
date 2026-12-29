//! Paquets d'une vidéo de TS, lus une fois dans l'ordre : octets de chaque image, et arrivée de chaque
//! paquet, demandée à son passage ([`ma_timing::ArrivalMap`] ne garde qu'une fenêtre).

use std::sync::Arc;

use ma_buffer::Entry;
use ma_core::{Discontinuities, Message, MessageSink};
use ma_io::{IoError, ReadAt};
use ma_timing::{ArrivalMap, Certainty};
use ma_ts::{AuInfo, EsPos, PacketFormat, PacketScanner, PesAssembler, ScannedPacket};

use super::tstd::{Fed, MAX_BATCH};
use crate::check::Stop;
use crate::pass_reader::{LostSegment, PassReader};
use crate::timing::Stopped;
use crate::timing::clock::Pcrs;

/// Paquets lus entre deux consultations de l'arrêt.
const STOP_EVERY: u32 = 8_192;
/// Premier octet qui suit la base d'un PCR.
const AFTER_PCR: u16 = 11;

/// Messages déjà dits à l'indexation.
struct Discard;

impl MessageSink for Discard {
    fn push(&mut self, _: Message) {}
}

/// Issue de la lecture d'une image.
pub(super) enum Got {
    /// Rangs de son premier et de son dernier octets de charge.
    Whole((u64, u64)),
    /// Le fichier ne rend pas tous les octets que l'index lui donne.
    Torn,
    /// Un segment n'est plus joignable.
    Lost(LostSegment),
}

/// Où reprendre : paquet qui finit une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Anchor {
    pub offset: u64,
    pub packet: u64,
    /// Rang de son premier octet de charge.
    pub rank: u64,
    /// Dernier paquet donné.
    pub fed_to: u64,
}
ma_buffer::wire::wire!(Anchor {
    offset,
    packet,
    rank,
    fed_to
});

/// Octets d'un paquet, à partager entre l'image qu'il finit et la suivante.
#[derive(Default)]
struct Piece {
    offset: u64,
    packet: u64,
    rank: u64,
    data: Vec<u8>,
}

/// Image en cours de lecture.
struct Target<'b> {
    au: &'b AuInfo,
    es: &'b mut Vec<u8>,
    first: Option<u64>,
}

enum Taken {
    More,
    Done,
    /// Le morceau est au-delà de l'image, qui n'est pas entière.
    Past,
}

impl Target<'_> {
    fn take(&mut self, p: &Piece) -> Taken {
        let (start, end) = (self.au.start, self.au.end);
        if p.offset > end.packet_offset || (self.first.is_none() && p.offset > start.packet_offset)
        {
            return Taken::Past;
        }
        if p.offset < start.packet_offset {
            return Taken::More;
        }
        let skip = |at: EsPos| (p.offset == at.packet_offset).then_some(usize::from(at.skip));
        let from = skip(start).unwrap_or(0);
        let to = skip(end);
        let Some(bytes) = p.data.get(from..to.unwrap_or(p.data.len())) else {
            return Taken::Past;
        };
        if !bytes.is_empty() {
            self.first.get_or_insert(p.rank + from as u64);
        }
        self.es.extend_from_slice(bytes);
        if to.is_some() {
            Taken::Done
        } else if self.es.len() > self.au.size as usize {
            Taken::Past
        } else {
            Taken::More
        }
    }
}

pub(super) struct Packets<'a> {
    reader: &'a PassReader,
    disc: Option<Arc<Discontinuities>>,
    format: PacketFormat,
    pid: u16,
    stopped: Stopped<'a>,
    /// `None` : à placer au début de l'image suivante.
    scanner: Option<PacketScanner<'a>>,
    /// Numéro dans le fichier − numéro du lecteur.
    base: u64,
    /// Octet qui suit le dernier paquet lu, et créneaux lus depuis `base`.
    pos: u64,
    seen: u64,
    /// Dernier paquet de la vidéo.
    last: u64,
    /// Segment perdu devant lequel le lecteur s'arrête.
    hole: Option<LostSegment>,
    junction: Option<(u64, bool)>,
    asm: Option<PesAssembler>,
    piece: Piece,
    /// Octets de charge vus.
    rank: u64,
    /// Les paquets jusqu'à celui-ci compris sont déjà donnés.
    given: Option<u64>,
    anchor: Option<Anchor>,
    since_stop: u32,
    pub es: Vec<u8>,
    pub batch: Vec<Fed>,
}

impl<'a> Packets<'a> {
    pub(super) fn new(
        reader: &'a PassReader,
        disc: Option<Arc<Discontinuities>>,
        (format, pid): (PacketFormat, u16),
        stopped: Stopped<'a>,
    ) -> Packets<'a> {
        Packets {
            reader,
            disc,
            format,
            pid,
            stopped,
            scanner: None,
            base: 0,
            pos: 0,
            seen: 0,
            last: 0,
            hole: None,
            junction: None,
            asm: None,
            piece: Piece::default(),
            rank: 0,
            given: None,
            anchor: None,
            since_stop: 0,
            es: Vec::new(),
            batch: Vec::new(),
        }
    }

    /// Reprend après l'image que `at` finit.
    pub(super) fn resume(&mut self, at: Anchor) {
        self.seek(at.offset, at.packet);
        self.rank = at.rank;
        self.given = Some(at.fed_to);
    }

    /// Fin de la dernière image lue, si elle est entière.
    pub(super) fn anchor(&self) -> Option<Anchor> {
        self.anchor
    }

    fn seek(&mut self, offset: u64, packet: u64) {
        self.scanner = Some(PacketScanner::new(self.reader, self.format, offset, None));
        self.base = packet;
        self.pos = offset;
        self.seen = 0;
        self.hole = None;
        self.asm = None;
        self.piece = Piece::default();
        self.junction = self.disc.as_ref().and_then(|d| d.next_after(offset));
    }

    /// Lit l'image `au`, de rang `idx`, dans `es`, et les paquets reçus depuis la précédente dans `batch`.
    pub(super) fn read(
        &mut self,
        idx: u32,
        au: &AuInfo,
        map: &mut ArrivalMap<Pcrs<'_>>,
    ) -> Result<Got, Stop> {
        self.es.clear();
        self.batch.clear();
        self.anchor = None;
        if self.scanner.is_none() {
            self.seek(au.start.packet_offset, au.packet_index);
        }
        let mut es = std::mem::take(&mut self.es);
        let mut target = Target {
            au,
            es: &mut es,
            first: None,
        };
        let got = self.collect(idx, &mut target, map);
        let first = target.first;
        self.es = es;
        Ok(match got? {
            Some(lost) => Got::Lost(lost),
            None => match (first, self.anchor) {
                (Some(first), Some(_)) if self.es.len() == au.size as usize => {
                    Got::Whole((first, first + u64::from(au.size) - 1))
                }
                _ => {
                    self.anchor = None;
                    Got::Torn
                }
            },
        })
    }

    /// `Some` : arrêté par un segment perdu.
    fn collect(
        &mut self,
        idx: u32,
        target: &mut Target<'_>,
        map: &mut ArrivalMap<Pcrs<'_>>,
    ) -> Result<Option<LostSegment>, Stop> {
        let mut fresh = !self.piece.data.is_empty();
        loop {
            if fresh {
                match target.take(&self.piece) {
                    Taken::More => {}
                    Taken::Past => return Ok(None),
                    Taken::Done => {
                        self.anchor = Some(Anchor {
                            offset: self.piece.offset,
                            packet: self.piece.packet,
                            rank: self.piece.rank,
                            fed_to: self.last.max(self.given.unwrap_or(0)),
                        });
                        return Ok(None);
                    }
                }
            }
            let Some(taken) = self.next(idx, map)? else {
                self.piece.data.clear();
                if self.hole.is_some() {
                    self.scanner = None;
                }
                return Ok(self.hole.clone());
            };
            fresh = taken;
        }
    }

    /// Paquet suivant de la vidéo : vrai s'il apporte des octets d'ES. `None` : plus rien à lire ici.
    fn next(&mut self, idx: u32, map: &mut ArrivalMap<Pcrs<'_>>) -> Result<Option<bool>, Stop> {
        loop {
            self.since_stop += 1;
            if self.since_stop >= STOP_EVERY {
                self.since_stop = 0;
                (self.stopped)()?;
            }
            let Some(scanner) = &mut self.scanner else {
                return Ok(None);
            };
            let p = match scanner.next(&mut Discard) {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(None),
                Err(e) => {
                    self.lose(e)?;
                    continue;
                }
            };
            self.pos = p.offset + self.format.size() as u64;
            self.seen = p.index + 1;
            if p.packet.header.pid != self.pid {
                continue;
            }
            let packet = self.base + p.index;
            let asm = self.asm.get_or_insert_with(|| {
                if p.packet.header.pusi {
                    PesAssembler::new(self.pid)
                } else {
                    PesAssembler::resuming(self.pid)
                }
            });
            // Jonctions franchies comme à l'indexation.
            let mut crossed = None;
            while let Some((at, lost)) = self.junction.filter(|j| j.0 <= p.offset) {
                crossed = Some(lost || crossed == Some(true));
                self.junction = self.disc.as_ref().and_then(|d| d.next_after(at));
            }
            if let Some(lost) = crossed {
                asm.junction(&p, lost, &mut Discard);
            }
            let duplicate = asm.repeats(&p);
            let chunk = asm.push(&p, &mut Discard);
            let payload = chunk.as_ref().map_or(0, |c| c.data.len());
            // Un paquet sauté jusqu'au début du PES suivant ne porte pas d'en-tête.
            let ignored = duplicate || (chunk.is_none() && !asm.in_header());
            let mut entry = entry(&p, payload, (duplicate, ignored));
            entry.decode_idx = idx;
            if let Some(c) = &chunk {
                self.piece.offset = c.pos.packet_offset;
                self.piece.packet = c.pes_start.map_or(packet, |s| self.base + s.packet_index);
                self.piece.rank = self.rank;
                self.piece.data.clear();
                self.piece.data.extend_from_slice(c.data);
            }
            let some = chunk.is_some_and(|c| !c.data.is_empty());
            if self.given.is_none_or(|g| packet > g) {
                self.last = packet;
                let seg = date(map, packet, &mut entry);
                if self.batch.len() <= MAX_BATCH {
                    self.batch.push(Fed {
                        entry,
                        rank: self.rank,
                        seg,
                        given: false,
                    });
                }
            }
            self.rank += payload as u64;
            return Ok(Some(some));
        }
    }

    /// Lecture en échec : ce qui précède le segment perdu se lit encore.
    fn lose(&mut self, e: IoError) -> Result<(), Stop> {
        if self.hole.is_some() {
            self.scanner = None;
            return Ok(());
        }
        let lost = self.reader.absorb(e, (self.pos, self.reader.len()))?;
        self.hole = Some(lost);
        let to = self.reader.failure_start(self.pos);
        self.base += std::mem::take(&mut self.seen);
        self.scanner = to
            .filter(|&to| to > self.pos)
            .map(|to| PacketScanner::new(self.reader, self.format, self.pos, Some(to)));
        Ok(())
    }
}

/// `ignored` : sa charge n'est ni de l'en-tête PES ni de l'ES.
fn entry(p: &ScannedPacket<'_>, payload: usize, (duplicate, ignored): (bool, bool)) -> Entry {
    let header = &p.packet.header;
    let all = p.packet.payload.len();
    let rest = if ignored || header.tei || header.afc & 1 == 0 {
        0
    } else {
        all.saturating_sub(payload)
    };
    Entry {
        t0: 0,
        t1: 0,
        bytes: 188,
        pes_header: u16::try_from(rest).unwrap_or(0),
        payload: u16::try_from(payload).unwrap_or(0),
        duplicate,
        decode_idx: 0,
        judged: false,
    }
}

/// Date les octets du paquet ; `None` : aucun instant.
fn date(map: &mut ArrivalMap<Pcrs<'_>>, packet: u64, entry: &mut Entry) -> Option<u32> {
    let mut first = map.arrival(packet, 0);
    let (seg, t1, last) = map.arrival(packet, 187)?;
    // Il porte le PCR d'une nouvelle base : son début est daté dans l'ancienne.
    if first.is_none_or(|f| f.0 != seg) {
        first = map.arrival(packet, AFTER_PCR);
    }
    let (_, t0, sure) = first.filter(|f| f.0 == seg)?;
    (entry.t0, entry.t1) = (t0, t1);
    entry.judged = (sure, last) == (Certainty::Exact, Certainty::Exact);
    Some(seg)
}
