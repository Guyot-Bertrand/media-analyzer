//! Relecture d'une plage d'ES par rejeu des paquets ([`read_es`]) ; relecture d'une entrée de
//! l'index avec sa carte ([`read_entry`], [`EsMap`] : paquet de chaque octet, perte qui
//! l'endommage), pour que le contrôle de syntaxe à la demande situe ses messages comme
//! l'indexation.

use ma_core::{Discontinuities, Integrity, LostWhy, Message, MessageSink};
use ma_io::{IoError, NetErrorKind, ReadAt};

use crate::bad_sync::{BadSyncRun, HeldSlot, MAX_BAD_SYNC_RUN, continues, readable};
use crate::index::{AuInfo, Guarded};
use crate::packet::{PacketFormat, SYNC_RUN};
use crate::pes::{EsChunk, EsPos, MAX_AU_BYTES, PesAssembler};
use crate::scan::{PacketScanner, ScanEvent, ScannedPacket};
use crate::syntax::BytePos;

/// Paquets **du PID** examinés au plus après le paquet de fin pour terminer un en-tête PES en
/// cours (un en-tête compte 3 paquets au plus), ou pour trouver la perte qui suit la fin d'une
/// entrée ([`read_entry`]).
const HEADER_TAIL_PACKETS: usize = 8;
/// Octets lus au plus pour cette recherche, tous PID confondus.
const HEADER_TAIL_BYTES: u64 = 4 << 20;
const HEADER_UNFINISHED: IoError = IoError::InvalidData("ts-es-read-header-unfinished");
const TOO_LARGE: IoError = IoError::InvalidData("ts-es-read-au-too-large");

/// Puits qui jette les messages d'une relecture (déjà émis lors de l'indexation).
struct Discard;

impl MessageSink for Discard {
    fn push(&mut self, _: Message) {}
}

/// Carte d'une entrée relue par `read_entry` : paquet qui porte chaque octet de l'entrée (offset
/// de son octet 0x47 et numéro dans le fichier, comme `ChunkRec::carrier` de l'indexation), et
/// paquet de la perte qui l'endommage (cause `Cause::loss` de l'indexation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EsMap {
    /// (octet de l'entrée, paquet qui le porte et porte les suivants jusqu'au prochain).
    carriers: Vec<(u64, BytePos)>,
    len: u64,
    loss: Option<u64>,
}

impl EsMap {
    /// Paquet qui porte l'octet `rel` de l'entrée ; `None` hors de l'entrée.
    #[must_use]
    pub fn pos(&self, rel: u64) -> Option<BytePos> {
        if rel >= self.len {
            return None;
        }
        let i = self.carriers.partition_point(|c| c.0 <= rel);
        i.checked_sub(1).map(|i| self.carriers[i].1)
    }

    /// Numéro du 1er paquet reçu sur le PID après la 1re perte située après le 1er octet de
    /// l'entrée et au plus à sa fin (règle de l'indexation) ; `None` sans perte.
    #[must_use]
    pub fn loss_packet(&self) -> Option<u64> {
        self.loss
    }

    fn clear(&mut self) {
        self.carriers.clear();
        self.len = 0;
        self.loss = None;
    }
}

/// État d'une relecture : octets collectés et bornes.
struct Replay<'b> {
    /// Discontinuités déclarées de la ressource (celles de l'indexation), et la prochaine :
    /// l'assembleur les franchit comme l'indexation (`PesAssembler::junction`).
    disc: Option<&'b Discontinuities>,
    junction: Option<(u64, bool)>,
    start: EsPos,
    end: EsPos,
    buf: &'b mut Vec<u8>,
    asm: Option<PesAssembler>,
    done: bool,
    /// Carte à remplir ([`read_entry`]).
    map: Option<&'b mut EsMap>,
    /// Numéro dans le fichier du 1er créneau du balayage en cours.
    base: u64,
    /// Numéro (dans le balayage en cours) du dernier paquet lu.
    last: Option<u64>,
    /// La fin de l'entrée a été atteinte au dernier octet d'un chunk : la perte qui précède le
    /// chunk suivant la touche encore (`g <= fin`), à chercher au-delà.
    look_past_end: bool,
    /// Recherche de cette perte en cours.
    tail: bool,
    /// Compteur de continuité du dernier paquet du PID lu (créneaux à synchro faux, D13).
    last_cc: Option<u8>,
    /// Paquets du PID vus dans le balayage en cours (borne `pid_budget`).
    seen: usize,
}

impl<'b> Replay<'b> {
    fn new(
        disc: Option<&'b Discontinuities>,
        (start, end): (EsPos, EsPos),
        buf: &'b mut Vec<u8>,
        map: Option<&'b mut EsMap>,
    ) -> Self {
        Replay {
            disc,
            junction: disc.and_then(|d| d.next_after(start.packet_offset)),
            start,
            end,
            buf,
            asm: None,
            done: false,
            map,
            base: 0,
            last: None,
            look_past_end: false,
            tail: false,
            last_cc: None,
            seen: 0,
        }
    }

    /// Paquet `p` du balayage : vrai si la relecture est finie.
    fn handle(
        &mut self,
        p: &ScannedPacket<'_>,
        pid: u16,
        pid_budget: Option<usize>,
    ) -> Result<bool, IoError> {
        self.last = Some(p.index);
        if p.packet.header.pid != pid {
            return Ok(false);
        }
        self.last_cc = Some(p.packet.header.cc);
        self.seen += 1;
        if pid_budget.is_some_and(|b| self.seen > b) {
            if self.tail {
                self.tail = false;
                self.done = true;
                return Ok(true);
            }
            return Err(HEADER_UNFINISHED);
        }
        // Le premier paquet du PID décide de l'état initial : début de PES, ou ES en cours
        // (sans historique de compteur, donc ni trou ni message à ce moment).
        let mut sink = Discard;
        let asm = self.asm.get_or_insert_with(|| {
            if p.packet.header.pusi {
                PesAssembler::new(pid)
            } else {
                PesAssembler::resuming(pid)
            }
        });
        // 1er paquet du PID après une ou plusieurs jonctions : franchies comme à l'indexation.
        let mut crossed = None;
        while let Some((at, lost)) = self.junction.filter(|j| j.0 <= p.offset) {
            crossed = Some(lost || crossed == Some(true));
            self.junction = self.disc.and_then(|d| d.next_after(at));
        }
        if let Some(lost) = crossed {
            asm.junction(p, lost, &mut sink);
        }
        if let Some(chunk) = asm.push(p, &mut sink) {
            self.take(&chunk, (p.offset, p.index))?;
        }
        // Perte cherchée après la fin, déjà constatée : le chunk qui la portera est au PES
        // suivant, parfois loin.
        if self.tail
            && let Some(index) = self.asm.as_ref().and_then(PesAssembler::pending_loss)
        {
            if let Some(m) = self.map.as_deref_mut() {
                m.loss = Some(self.base + index);
            }
            self.tail = false;
            self.done = true;
        }
        Ok(self.done)
    }

    /// Créneau d'une suite `BadSync` lue : lu comme un paquet du PID dans les cas où
    /// l'indexation l'a lu (même règle, voir `BadSyncRun`). Sans historique du PID, le créneau
    /// est le 1er paquet du PID de la relecture, donc le début de la plage : l'index le désigne
    /// parce que l'indexation l'a lu.
    fn held_slot(
        &mut self,
        slot: &HeldSlot,
        pid: u16,
        pid_budget: Option<usize>,
    ) -> Result<bool, IoError> {
        let Some(p) = slot.packet() else {
            return Ok(false);
        };
        let h = p.packet.header;
        let coherent = if self.last_cc.is_some() {
            continues(self.last_cc, h)
        } else {
            readable(h)
        };
        if h.pid != pid || !coherent {
            return Ok(false);
        }
        self.handle(&p, pid, pid_budget)
    }

    /// Perte devant `chunk` (paquet `index` du balayage) : la 1re retenue dans la carte.
    fn note_loss(&mut self, chunk: &EsChunk<'_>, index: u64) {
        let base = self.base;
        if let Some(m) = self.map.as_deref_mut()
            && chunk.gap_before
            && m.loss.is_none()
        {
            m.loss = Some(base + chunk.loss_packet.unwrap_or(index));
        }
    }

    /// Retient la part de `chunk` comprise dans `[start, end)` ; `carrier` : offset et numéro
    /// (dans le balayage) du paquet qui l'a rendu.
    fn take(&mut self, chunk: &EsChunk<'_>, carrier: (u64, u64)) -> Result<(), IoError> {
        if self.tail {
            // Au-delà de la fin : seule une perte qui précède le 1er octet suivant compte.
            self.note_loss(chunk, carrier.1);
            if chunk.gap_before || !chunk.data.is_empty() {
                self.tail = false;
                self.done = true;
            }
            return Ok(());
        }
        let (anchor, from) = (chunk.pos.packet_offset, usize::from(chunk.pos.skip));
        if anchor > self.end.packet_offset {
            self.done = true;
            return Ok(());
        }
        if !self.buf.is_empty() {
            self.note_loss(chunk, carrier.1);
        }
        let lo = if anchor == self.start.packet_offset {
            usize::from(self.start.skip).saturating_sub(from)
        } else {
            0
        };
        let mut whole = false;
        let hi = if anchor == self.end.packet_offset {
            self.done = true;
            let hi = usize::from(self.end.skip).saturating_sub(from);
            whole = hi >= chunk.data.len();
            hi
        } else {
            usize::MAX
        };
        let hi = hi.min(chunk.data.len());
        if lo < hi {
            if self.buf.len() + (hi - lo) > MAX_AU_BYTES {
                return Err(TOO_LARGE);
            }
            let base = self.base;
            if let Some(m) = self.map.as_deref_mut() {
                m.carriers.push((
                    self.buf.len() as u64,
                    BytePos {
                        offset: carrier.0,
                        packet: Some(base + carrier.1),
                    },
                ));
                m.len = (self.buf.len() + hi - lo) as u64;
            }
            self.buf.extend_from_slice(&chunk.data[lo..hi]);
        }
        if self.done
            && whole
            && self.look_past_end
            && self.map.as_ref().is_some_and(|m| m.loss.is_none())
        {
            self.done = false;
            self.tail = true;
        }
        Ok(())
    }

    /// Rejoue les paquets de `[from, limit)` ; s'arrête dès que la fin de la plage est atteinte.
    /// Au-delà de `pid_budget` paquets du PID : fin de la recherche d'une perte, sinon en-tête
    /// non terminé (erreur). Les créneaux à synchro faux sont lus comme l'indexation les lit
    /// (D13) : une suite encore ouverte à `limit` est suivie au-delà jusqu'à sa fin (au plus
    /// `MAX_BAD_SYNC_RUN` créneaux et le paquet qui la close), pour la même décision ; sans
    /// suite ouverte, rien n'est lu au-delà de `limit`.
    fn run(
        &mut self,
        src: &Guarded<'_>,
        format: PacketFormat,
        pid: u16,
        (from, limit): (u64, u64),
        pid_budget: Option<usize>,
    ) -> Result<(), IoError> {
        self.seen = 0;
        let period = format.size() as u64;
        let mut held = BadSyncRun::new(period);
        let mut sink = Discard;
        let lookahead = (SYNC_RUN as u64 - 1) * period;
        let mut scanner = PacketScanner::new(src, format, from, Some(limit));
        // Numéros du balayage repris (voir plus bas) : ceux du balayage d'origine.
        let mut renumber = None;
        while !self.done {
            let Some(ev) = scanner.next_event(&mut sink)? else {
                break;
            };
            // Reprise hors grille jugée sur une fenêtre tronquée par `limit` (la recherche de
            // synchro ne vérifie pas les synchros à la période au-delà) : un 0x47 de la charge
            // utile d'un créneau faux juste avant `limit` passerait pour une reprise, et le
            // créneau serait perdu alors que l'indexation, qui voit la suite, le garde. Le
            // balayage reprend alors au créneau perdu, avec la fenêtre entière (`SYNC_RUN - 1`
            // paquets au-delà de `limit`, vus sans être lus : `step` s'arrête au 1er événement
            // de `limit` ou après) ; une seule fois.
            if let ScanEvent::Resync {
                lost,
                resumed,
                index,
            } = ev
                && renumber.is_none()
                && resumed + lookahead >= limit
            {
                scanner = PacketScanner::new(src, format, lost, Some(limit + lookahead));
                renumber = Some(index);
                continue;
            }
            let ev = shifted(ev, renumber.unwrap_or(0));
            if self.step(&ev, &mut held, limit, pid, pid_budget)? {
                return Ok(());
            }
        }
        // Octets illisibles atteints : la suite ouverte est oubliée, comme à l'indexation.
        let Some(next) = held.next_offset().filter(|_| !self.done && !src.failed()) else {
            return Ok(());
        };
        let past = (MAX_BAD_SYNC_RUN as u64 + 1) * period;
        let mut scanner = PacketScanner::new(src, format, next, Some(limit.saturating_add(past)));
        while let Some(ev) = scanner.next_event(&mut sink)? {
            if self.step(&ev, &mut held, limit, pid, pid_budget)? || held.is_empty() {
                break;
            }
        }
        Ok(())
    }

    /// Événement `ev` du balayage de `[.., limit)` : vrai si la relecture s'arrête. Au-delà de
    /// `limit`, seuls les créneaux d'une suite commencée avant et le paquet qui la close
    /// comptent ; seuls les créneaux d'avant `limit` sont lus.
    fn step(
        &mut self,
        ev: &ScanEvent<'_>,
        held: &mut BadSyncRun,
        limit: u64,
        pid: u16,
        pid_budget: Option<usize>,
    ) -> Result<bool, IoError> {
        match ev {
            ScanEvent::Packet(p) => {
                for slot in held
                    .end_before(p.offset)
                    .iter()
                    .filter(|s| s.offset < limit)
                {
                    if self.held_slot(slot, pid, pid_budget)? {
                        return Ok(true);
                    }
                    // Créneau de la plage, lu ou non : il a son numéro (base du balayage suivant).
                    self.last = Some(slot.index);
                }
                held.clear();
                Ok(p.offset >= limit || self.handle(p, pid, pid_budget)?)
            }
            ScanEvent::BadSync { offset, .. } if *offset >= limit && held.is_empty() => Ok(true),
            ScanEvent::BadSync { offset, index, raw } => {
                if *offset < limit {
                    self.last = Some(*index);
                }
                held.push(HeldSlot {
                    offset: *offset,
                    index: *index,
                    raw: **raw,
                });
                Ok(false)
            }
            ScanEvent::BadAdaptation { offset, .. } | ScanEvent::Resync { lost: offset, .. } => {
                held.clear();
                Ok(*offset >= limit)
            }
        }
    }

    /// [`Self::run`] sur `[from, limit)`, segments perdus sautés comme par l'indexation : lecture
    /// en échec dans un segment perdu, reprise à la fin de ce segment (les octets sautés n'ont pas
    /// de numéro de paquet). Recherche d'une perte au-delà de la fin (`tail`) : la reprise n'est
    /// pas bornée par `limit`, le segment perdu peut être plus grand.
    ///
    /// # Errors
    /// L'échec de la lecture, si elle est annulée, si le segment en échec n'est pas un segment
    /// perdu, ou s'il ne finit pas avant `limit`.
    fn scan(
        &mut self,
        src: &dyn ReadAt,
        format: PacketFormat,
        pid: u16,
        (mut from, mut limit): (u64, u64),
        pid_budget: Option<usize>,
    ) -> Result<(), IoError> {
        let src = Guarded::new(src);
        loop {
            let end = self.run(&src, format, pid, (from, limit), pid_budget);
            let (at, e) = match end {
                Ok(()) => match src.take_failure() {
                    Some(f) => f,
                    None => return Ok(()),
                },
                Err(e @ (IoError::Net { .. } | IoError::Truncated { .. })) => {
                    (src.take_failed_at().unwrap_or(from), e)
                }
                Err(e) => return Err(e),
            };
            if self.done || at >= limit {
                return Ok(());
            }
            let resume = self
                .disc
                .and_then(|d| d.lost_end(at))
                .filter(|&j| j < src.len() && (self.tail || j < limit))
                .filter(|_| !cancelled(&e));
            let Some(j) = resume else {
                return Err(e);
            };
            self.base += self.last.take().map_or(0, |l| l + 1);
            if self.tail {
                limit = j.saturating_add(HEADER_TAIL_BYTES);
            }
            from = j;
        }
    }

    /// Rejoue `[start, end)` : paquets jusqu'à celui de fin (exclu à `skip == 0`, lu en entier
    /// sinon), puis, s'il le faut, les paquets du PID qui suivent (en-tête PES de la borne
    /// `end` en cours, ou perte qui suit la fin d'une entrée).
    fn replay(&mut self, src: &dyn ReadAt, format: PacketFormat, pid: u16) -> Result<(), IoError> {
        let (start, end) = (self.start, self.end);
        let packet_end = end.packet_offset
            + if end.skip == 0 {
                0
            } else {
                format.tail() as u64
            };
        self.scan(src, format, pid, (start.packet_offset, packet_end), None)?;
        let pending = self.asm.as_ref().is_some_and(PesAssembler::in_header);
        if !self.done && (self.tail || (end.skip > 0 && pending)) {
            let next = end.packet_offset + format.size() as u64;
            // Numérotation continue : le 1er créneau suivant suit le dernier paquet lu.
            self.base += self.last.take().map_or_else(
                || (next - start.packet_offset) / format.size() as u64,
                |l| l + 1,
            );
            let limit = next + HEADER_TAIL_BYTES;
            match self.scan(src, format, pid, (next, limit), Some(HEADER_TAIL_PACKETS)) {
                // Les octets de l'entrée sont tous lus ; la perte cherchée reste inconnue.
                Err(e @ (IoError::Net { .. } | IoError::Truncated { .. }))
                    if self.tail && !cancelled(&e) =>
                {
                    return Ok(());
                }
                end => end?,
            }
            if !self.done && !self.tail {
                // Jamais une plage silencieusement courte : l'assemblage en direct aurait des
                // octets.
                return Err(HEADER_UNFINISHED);
            }
        }
        Ok(())
    }
}

/// Lecture annulée par l'appelant : jamais un segment perdu.
fn cancelled(e: &IoError) -> bool {
    matches!(
        e,
        IoError::Net {
            kind: NetErrorKind::Cancelled,
            ..
        }
    )
}

/// `ev` d'un balayage commencé au créneau numéro `by` du balayage d'origine, renuméroté comme
/// dans celui-ci.
fn shifted(ev: ScanEvent<'_>, by: u64) -> ScanEvent<'_> {
    match ev {
        ScanEvent::Packet(p) => ScanEvent::Packet(ScannedPacket {
            index: p.index + by,
            ..p
        }),
        ScanEvent::BadSync { offset, index, raw } => ScanEvent::BadSync {
            offset,
            index: index + by,
            raw,
        },
        ScanEvent::BadAdaptation {
            offset,
            index,
            header,
        } => ScanEvent::BadAdaptation {
            offset,
            index: index + by,
            header,
        },
        ScanEvent::Resync {
            lost,
            resumed,
            index,
        } => ScanEvent::Resync {
            lost,
            resumed,
            index: index + by,
        },
    }
}

/// Relit les octets d'ES de `[start, end)` dans `buf` (vidé d'abord).
///
/// Rejoue `PacketScanner` et `PesAssembler` à partir de `start.packet_offset` (voir la
/// documentation de [`EsPos`] pour la sémantique des positions) et renvoie exactement les octets
/// de l'assemblage en direct, y compris autour d'un trou de continuité. Les messages du rejeu
/// sont jetés. Le paquet `end.packet_offset` n'est pas lu quand `end.skip == 0` ; sinon rien
/// n'est lu au-delà, sauf pour finir l'en-tête PES en cours (8 paquets du PID au plus, 4 Mio au
/// plus) ; si l'en-tête n'est pas fini alors, c'est `InvalidData("ts-es-read-header-unfinished")`.
/// Un créneau à octet de synchro faux en fin de plage se juge comme dans l'indexation : la suite
/// d'un créneau faux (une suite ouverte, ou les `SYNC_RUN - 1` paquets qui confirment une
/// reprise) est vue au-delà, sans être lue.
///
/// # Errors
/// Erreur d'E/S de la source, ou `InvalidData("ts-es-read-au-too-large")` si la plage dépasse
/// `MAX_AU_BYTES`, ou en-tête PES de la borne `end` introuvable (`InvalidData`).
pub fn read_es(
    src: &dyn ReadAt,
    format: PacketFormat,
    pid: u16,
    start: EsPos,
    end: EsPos,
    buf: &mut Vec<u8>,
) -> Result<(), IoError> {
    read_es_across(src, format, None, pid, (start, end), buf)
}

/// [`read_es`] d'une ressource à discontinuités déclarées `disc` (celles de son indexation) : un
/// PES ne continue pas au-delà de l'une d'elles.
pub(crate) fn read_es_across(
    src: &dyn ReadAt,
    format: PacketFormat,
    disc: Option<&Discontinuities>,
    pid: u16,
    (start, end): (EsPos, EsPos),
    buf: &mut Vec<u8>,
) -> Result<(), IoError> {
    buf.clear();
    if start >= end {
        return Ok(());
    }
    Replay::new(disc, (start, end), buf, None).replay(src, format, pid)
}

/// Relit l'entrée `au` du PID `pid` dans `buf` (comme [`read_es`]) et remplit sa carte `map` :
/// paquet de chaque octet (numéros comptés depuis `au.packet_index`) et, pour une entrée
/// endommagée, 1er paquet reçu après la perte. Une perte qui suit le dernier octet de l'entrée
/// la touche aussi (règle de l'indexation) : elle est cherchée dans les paquets du PID qui
/// suivent (8 au plus), au-delà d'un segment perdu s'il le faut. `disc` : discontinuités déclarées de l'indexation.
///
/// # Errors
/// Celles de [`read_es`].
pub(crate) fn read_entry(
    src: &dyn ReadAt,
    format: PacketFormat,
    disc: Option<&Discontinuities>,
    pid: u16,
    au: &AuInfo,
    buf: &mut Vec<u8>,
    map: &mut EsMap,
) -> Result<(), IoError> {
    buf.clear();
    map.clear();
    if au.start >= au.end {
        return Ok(());
    }
    let mut r = Replay::new(disc, (au.start, au.end), buf, Some(map));
    r.base = au.packet_index;
    r.look_past_end = au.damaged;
    r.replay(src, format, pid)?;
    // Image au début perdu dont les octets reçus commencent juste après la perte.
    let lost = match au.integrity {
        // Le début n'est pas perdu : il est hors du fichier, ou avant la PMT.
        Integrity::StartLost(l) => !matches!(
            l.why,
            LostWhy::CaptureStart | LostWhy::BeforePmt | LostWhy::NearPmt
        ),
        _ => false,
    };
    if lost && map.loss.is_none() {
        map.loss = Some(au.packet_index);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]
mod tests {
    use super::*;
    use crate::packet::PacketFormat;
    use crate::pes::{MAX_AU_BYTES, PesAssembler};
    use crate::scan::PacketScanner;
    use crate::testutil::{packet, pes_bytes, pes_packets, repacketize};
    use ma_core::{StampSource, VecSink};
    use ma_io::testing::MemSource;
    use std::sync::atomic::{AtomicU64, Ordering};

    const PID: u16 = 0x100;

    fn es(n: usize, seed: u8) -> Vec<u8> {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(13).wrapping_add(seed))
            .collect()
    }

    /// Flux de test : 4 PES, dont un à en-tête sur 2 paquets, des paquets d'un autre PID, un
    /// paquet perdu, un doublon, un paquet TEI et un brouillé.
    fn stream() -> Vec<u8> {
        let mut cc = 0u8;
        let mut packets: Vec<[u8; 188]> = Vec::new();
        let mut add = |packets: &mut Vec<[u8; 188]>, pes: &[u8], first: usize| {
            let p = pes_packets(PID, cc, pes, first);
            cc = cc.wrapping_add(p.len() as u8);
            packets.extend(p);
        };
        add(
            &mut packets,
            &pes_bytes(Some(100), Some(90), &es(900, 1)),
            184,
        );
        packets.push(packet(0x200, true, 0, None, &[5; 100]));
        add(&mut packets, &pes_bytes(Some(200), None, &es(700, 2)), 12);
        packets.push(packet(0x200, false, 1, None, &[6; 100]));
        let third = packets.len();
        add(&mut packets, &pes_bytes(Some(300), None, &es(1200, 3)), 184);
        let fourth = packets.len();
        add(&mut packets, &pes_bytes(Some(400), None, &es(1000, 4)), 184);
        // Dégâts : paquet retiré et doublon (PES 3), TEI et brouillé (PES 4).
        packets.remove(third + 2);
        packets.insert(third + 6, packets[third + 5]);
        packets[fourth + 3][1] |= 0x80;
        packets[fourth + 4][3] |= 0x80;
        packets.into_iter().flatten().collect()
    }

    /// Chunks de l'assemblage en direct : (`pos`, octets, `gap_before`).
    fn live(data: &[u8], format: PacketFormat) -> Vec<(EsPos, Vec<u8>, bool)> {
        let src = MemSource::new(data.to_vec());
        let start = format.sync_offset() as u64;
        let mut sc = PacketScanner::new(&src, format, start, None);
        let mut asm = PesAssembler::new(PID);
        let mut sink = VecSink::default();
        let mut out = Vec::new();
        while let Some(p) = sc.next(&mut sink).unwrap() {
            if let Some(c) = asm.push(&p, &mut sink) {
                out.push((c.pos, c.data.to_vec(), c.gap_before));
            }
        }
        out
    }

    /// Toutes les positions d'octet du flux d'ES en direct, avec leur rang dans l'ES concaténé.
    fn positions(chunks: &[(EsPos, Vec<u8>, bool)]) -> (Vec<u8>, Vec<(EsPos, usize)>) {
        let mut es = Vec::new();
        let mut pos = Vec::new();
        for (p, d, _) in chunks {
            for n in 0..=d.len() {
                pos.push((
                    EsPos {
                        packet_offset: p.packet_offset,
                        skip: p.skip + n as u16,
                    },
                    es.len() + n,
                ));
            }
            es.extend(d);
        }
        assert!(
            pos.windows(2).all(|w| w[0].0 < w[1].0),
            "positions strictement croissantes"
        );
        (es, pos)
    }

    #[test]
    fn read_es_equals_live_assembly_for_every_range_and_format() {
        let ts = stream();
        for format in [
            PacketFormat::Ts188,
            PacketFormat::Tts192,
            PacketFormat::Rs204,
            PacketFormat::Ts208,
        ] {
            let data = repacketize(&ts, format);
            let chunks = live(&data, format);
            assert!(chunks.iter().any(|c| c.2), "le flux contient des trous");
            let (all, pos) = positions(&chunks);
            let src = MemSource::new(data);
            let mut buf = Vec::new();
            // Début et fin pris à chaque 7e position (début, milieu et fin de paquets).
            for (i, &(s, si)) in pos.iter().enumerate().step_by(7) {
                for &(e, ei) in pos.iter().skip(i).step_by(11) {
                    // Deux positions ne désignant que des fins de chunks différents du même octet
                    // (skip = longueur du chunk / skip = 0 du chunk suivant) sont équivalentes.
                    read_es(&src, format, PID, s, e, &mut buf).unwrap();
                    assert_eq!(buf, all[si..ei], "{format:?} {s:?}..{e:?}");
                }
            }
        }
    }

    /// Octets d'ES de l'assemblage en direct : paquet qui porte chacun (offset, numéro), et
    /// trous (rang dans l'ES, 1er paquet reçu après).
    #[allow(clippy::type_complexity)]
    fn live_carriers(data: &[u8]) -> (Vec<(EsPos, (u64, u64))>, Vec<(usize, u64)>) {
        let src = MemSource::new(data.to_vec());
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut asm = PesAssembler::new(PID);
        let mut sink = VecSink::default();
        let (mut bytes, mut gaps) = (Vec::new(), Vec::new());
        while let Some(p) = sc.next(&mut sink).unwrap() {
            if let Some(c) = asm.push(&p, &mut sink) {
                if c.gap_before && gaps.last().map(|g: &(usize, u64)| g.0) != Some(bytes.len()) {
                    gaps.push((bytes.len(), c.loss_packet.unwrap()));
                }
                for n in 0..c.data.len() {
                    let pos = EsPos {
                        packet_offset: c.pos.packet_offset,
                        skip: c.pos.skip + n as u16,
                    };
                    bytes.push((pos, (p.offset, p.index)));
                }
            }
        }
        (bytes, gaps)
    }

    #[test]
    #[allow(clippy::too_many_lines)] // un flux, toutes ses pertes
    fn read_entry_maps_every_byte_and_the_loss() {
        let ts = stream();
        let (bytes, gaps) = live_carriers(&ts);
        assert!(!gaps.is_empty());
        let index_of = |offset: u64| {
            bytes
                .iter()
                .find(|b| b.1.0 == offset)
                .map_or(offset / 188, |b| b.1.1)
        };
        let src = MemSource::new(ts);
        let (mut buf, mut map) = (Vec::new(), EsMap::default());
        let n = bytes.len();
        // Plages [s, e) : fin sur le dernier octet d'un paquet (une perte qui suit la touche).
        let ends: Vec<usize> = (1..n)
            .filter(|&e| bytes[e].1 != bytes[e - 1].1)
            .chain([n])
            .collect();
        let (mut inside, mut at_end) = (0, 0);
        for s in (0..n).step_by(97) {
            for &e in ends.iter().filter(|&&e| e > s).step_by(3) {
                let last = bytes[e - 1].0;
                let gap = gaps.iter().find(|g| g.0 > s && g.0 <= e);
                match gap {
                    Some(g) if g.0 == e => at_end += 1,
                    Some(_) => inside += 1,
                    None => {}
                }
                let loss = gap.map(|g| g.1);
                let au = AuInfo {
                    start: bytes[s].0,
                    end: EsPos {
                        packet_offset: last.packet_offset,
                        skip: last.skip + 1,
                    },
                    size: 0,
                    pts: 0,
                    pts_raw: 0,
                    dts: None,
                    pts_estimated: false,
                    damaged: loss.is_some(),
                    params: ma_es::ParamSet::default(),
                    pes_packet: 0,
                    packet_index: index_of(bytes[s].0.packet_offset),
                    nal_type: 0,
                    fields: 1,
                    captions: false,
                    random_access: None,
                    ends: ma_es::AuEnds::default(),
                    stamps: ma_core::StampFlags::NONE,
                    display_fields: 0,
                    packet_span: 0,
                    integrity: if loss.is_some() {
                        Integrity::Damaged
                    } else {
                        Integrity::Whole
                    },
                    pts_source: StampSource::Read,
                    dts_estimated: None,
                    reference: false,
                    depends_on: None,
                };
                read_entry(
                    &src,
                    PacketFormat::Ts188,
                    None,
                    PID,
                    &au,
                    &mut buf,
                    &mut map,
                )
                .unwrap();
                assert_eq!(buf.len(), e - s, "{s}..{e}");
                for (rel, b) in bytes[s..e].iter().enumerate() {
                    let at = map.pos(rel as u64).unwrap();
                    assert_eq!(
                        (at.offset, at.packet),
                        (b.1.0, Some(b.1.1)),
                        "{s}..{e} {rel}"
                    );
                }
                assert_eq!(map.pos((e - s) as u64), None);
                assert_eq!(map.loss_packet(), loss, "{s}..{e}");
            }
        }
        assert!(inside > 0 && at_end > 0, "{inside} {at_end}");
        // Entrée vide : carte vide.
        let au = AuInfo {
            end: EsPos {
                packet_offset: 0,
                skip: 0,
            },
            ..AuInfo {
                start: bytes[0].0,
                end: bytes[0].0,
                size: 0,
                pts: 0,
                pts_raw: 0,
                dts: None,
                pts_estimated: false,
                damaged: true,
                params: ma_es::ParamSet::default(),
                pes_packet: 0,
                packet_index: 0,
                nal_type: 0,
                fields: 1,
                captions: false,
                random_access: None,
                ends: ma_es::AuEnds::default(),
                stamps: ma_core::StampFlags::NONE,
                display_fields: 0,
                packet_span: 0,
                integrity: Integrity::Damaged,
                pts_source: StampSource::Read,
                dts_estimated: None,
                reference: false,
                depends_on: None,
            }
        };
        read_entry(
            &src,
            PacketFormat::Ts188,
            None,
            PID,
            &au,
            &mut buf,
            &mut map,
        )
        .unwrap();
        assert!(buf.is_empty() && map.pos(0).is_none() && map.loss_packet().is_none());
    }

    /// Entrée close sur un créneau à synchro faux (lu) et suivie d'une perte : la perte se
    /// cherche au-delà de la fin, dans un 2e balayage numéroté à partir du dernier créneau ou
    /// paquet du 1er (`Replay::last`), et non de la distance en octets (200 octets parasites hors
    /// grille plus tôt). Le numéro du paquet de la perte est celui de l'assemblage en direct, et
    /// le créneau, dernier avant la borne du 1er balayage, est lu (sa charge utile contient des
    /// 0x47, qui ne passent pas pour une reprise).
    #[test]
    fn loss_after_an_entry_closed_on_a_bad_sync_slot_keeps_its_number() {
        let mut ts = stream();
        ts.splice(5 * 188..5 * 188, [0u8; 200]);
        let (bytes, gaps) = live_carriers(&ts);
        let &(e, loss) = gaps.first().unwrap();
        let last = bytes[e - 1];
        // Fin de l'entrée au dernier octet de son paquet : la perte qui suit la touche.
        assert_ne!(bytes[e].1.0, last.1.0);
        let au = AuInfo {
            start: bytes[0].0,
            end: EsPos {
                packet_offset: last.0.packet_offset,
                skip: last.0.skip + 1,
            },
            size: 0,
            pts: 0,
            pts_raw: 0,
            dts: None,
            pts_estimated: false,
            damaged: true,
            params: ma_es::ParamSet::default(),
            pes_packet: 0,
            packet_index: 0,
            nal_type: 0,
            fields: 1,
            captions: false,
            random_access: None,
            ends: ma_es::AuEnds::default(),
            stamps: ma_core::StampFlags::NONE,
            display_fields: 0,
            packet_span: 0,
            integrity: Integrity::Damaged,
            pts_source: StampSource::Read,
            dts_estimated: None,
            reference: false,
            depends_on: None,
        };
        let read = |data: Vec<u8>| {
            let src = MemSource::new(data);
            let (mut buf, mut map) = (Vec::new(), EsMap::default());
            read_entry(
                &src,
                PacketFormat::Ts188,
                None,
                PID,
                &au,
                &mut buf,
                &mut map,
            )
            .unwrap();
            (buf, map.loss_packet())
        };
        let clean = read(ts.clone());
        assert_eq!((clean.0.len(), clean.1), (e, Some(loss)));
        let at = usize::try_from(last.1.0).unwrap();
        assert!(ts[at + 4..at + 188].contains(&0x47));
        let mut slot = ts;
        slot[at] = 0;
        assert_eq!(read(slot), clean);
    }

    /// Entrée de `ts` du début de l'ES au dernier octet avant la 1re perte (endommagée : la
    /// perte qui suit sa fin la touche), d'après l'assemblage en direct ; avec le rang de cet
    /// octet de fin, le numéro du paquet de la perte et le paquet (offset, numéro) qui porte
    /// l'octet de fin.
    fn entry_before_first_loss(ts: &[u8]) -> (AuInfo, usize, u64, (u64, u64)) {
        let (bytes, gaps) = live_carriers(ts);
        let &(e, loss) = gaps.first().unwrap();
        let last = bytes[e - 1];
        assert_ne!(bytes[e].1.0, last.1.0);
        let au = AuInfo {
            start: bytes[0].0,
            end: EsPos {
                packet_offset: last.0.packet_offset,
                skip: last.0.skip + 1,
            },
            size: 0,
            pts: 0,
            pts_raw: 0,
            dts: None,
            pts_estimated: false,
            damaged: true,
            params: ma_es::ParamSet::default(),
            pes_packet: 0,
            packet_index: 0,
            nal_type: 0,
            fields: 1,
            captions: false,
            random_access: None,
            ends: ma_es::AuEnds::default(),
            stamps: ma_core::StampFlags::NONE,
            display_fields: 0,
            packet_span: 0,
            integrity: Integrity::Damaged,
            pts_source: StampSource::Read,
            dts_estimated: None,
            reference: false,
            depends_on: None,
        };
        (au, e, loss, last.1)
    }

    /// Octets, paquet de l'octet `rel` et perte de l'entrée `au` relue dans `data`.
    fn read_au(data: Vec<u8>, au: &AuInfo, rel: u64) -> (Vec<u8>, Option<BytePos>, Option<u64>) {
        let src = MemSource::new(data);
        let (mut buf, mut map) = (Vec::new(), EsMap::default());
        read_entry(&src, PacketFormat::Ts188, None, PID, au, &mut buf, &mut map).unwrap();
        let at = map.pos(rel);
        (buf, at, map.loss_packet())
    }

    /// Vraie reprise hors grille juste avant le dernier paquet de l'entrée (10 octets parasites
    /// devant lui) : jugée sur une fenêtre tronquée, elle relance le balayage, qui rend la même
    /// reprise, renumérotée. Octets, paquet de l'octet de fin et perte : ceux de l'assemblage en
    /// direct.
    #[test]
    fn off_grid_resync_near_the_limit_reads_as_live() {
        let mut ts = stream();
        ts.splice(5 * 188..5 * 188, [0u8; 200]);
        let (au, e, _, last) = entry_before_first_loss(&ts);
        let want = read_au(ts.clone(), &au, e as u64 - 1).0;
        let at = usize::try_from(last.0).unwrap();
        let mut junk = ts;
        junk.splice(at..at, [0u8; 10]);
        let (au, e2, loss, last) = entry_before_first_loss(&junk);
        assert_eq!(e2, e);
        let got = read_au(junk, &au, e as u64 - 1);
        let carrier = BytePos {
            offset: last.0,
            packet: Some(last.1),
        };
        assert_eq!(got, (want, Some(carrier), Some(loss)));
    }

    /// « Candidat suspect » près de la borne : l'avant-dernier paquet de l'entrée (0x47) est
    /// suivi d'un créneau à synchro faux (le dernier), et un 0x47 à la même place de leurs deux
    /// charges simule une reprise hors grille juste après lui. Jugée sur une fenêtre tronquée,
    /// cette reprise ferait perdre le paquet ; le balayage repris la rejette, le paquet est lu
    /// et le créneau retenu, clos par le paquet qui suit, l'est aussi (comme dans
    /// l'indexation). Octets, paquet de l'octet de fin et perte : ceux du même flux sans le
    /// créneau faux, dans l'assemblage en direct.
    #[test]
    fn suspect_candidate_near_the_limit_is_read_by_the_resumed_scan() {
        let mut ts = stream();
        ts.splice(5 * 188..5 * 188, [0u8; 200]);
        let (_, _, _, last) = entry_before_first_loss(&ts);
        let at = usize::try_from(last.0).unwrap();
        let before = at - 188;
        ts[before + 100] = 0x47;
        ts[at + 100] = 0x47;
        let (au, e, loss, last) = entry_before_first_loss(&ts);
        let want = read_au(ts.clone(), &au, e as u64 - 1);
        let carrier = BytePos {
            offset: last.0,
            packet: Some(last.1),
        };
        assert_eq!((&want.1, want.2), (&Some(carrier), Some(loss)));
        let mut bad = ts;
        bad[at] = 0;
        assert_eq!(read_au(bad, &au, e as u64 - 1), want);
    }

    #[test]
    fn read_es_whole_stream_and_empty_ranges() {
        let ts = stream();
        let chunks = live(&ts, PacketFormat::Ts188);
        let (all, _) = positions(&chunks);
        let src = MemSource::new(ts);
        let mut buf = vec![1, 2, 3];
        let first = chunks[0].0;
        let far = EsPos {
            packet_offset: 1 << 40,
            skip: 0,
        };
        read_es(&src, PacketFormat::Ts188, PID, first, far, &mut buf).unwrap();
        assert_eq!(buf, all);
        // Plage vide ou inversée : tampon vidé, pas d'erreur.
        buf.push(9);
        read_es(&src, PacketFormat::Ts188, PID, first, first, &mut buf).unwrap();
        assert!(buf.is_empty());
        buf.push(9);
        read_es(&src, PacketFormat::Ts188, PID, far, first, &mut buf).unwrap();
        assert!(buf.is_empty());
    }

    #[test]
    fn read_es_from_a_pes_whose_header_spans_two_packets() {
        let ts = stream();
        let chunks = live(&ts, PacketFormat::Ts188);
        // Le 2e PES a son en-tête sur 2 paquets : son 1er chunk est ancré au paquet du PUSI.
        let spanning = chunks
            .iter()
            .find(|c| c.0.skip == 0 && c.1.starts_with(&es(10, 2)))
            .unwrap();
        let sp = packet_offset_of_second_pes();
        assert_eq!(spanning.0.packet_offset, sp);
        let src = MemSource::new(ts);
        let mut buf = Vec::new();
        let end = EsPos {
            packet_offset: sp,
            skip: 20,
        };
        read_es(&src, PacketFormat::Ts188, PID, spanning.0, end, &mut buf).unwrap();
        assert_eq!(buf, es(20, 2));
        // Fin à skip = 0 : le paquet de fin est exclu.
        let end = EsPos {
            packet_offset: sp,
            skip: 0,
        };
        read_es(&src, PacketFormat::Ts188, PID, spanning.0, end, &mut buf).unwrap();
        assert!(buf.is_empty());
    }

    /// Offset du 1er paquet du 2e PES de `stream` (900 octets + 19 d'en-tête = 5 paquets, puis
    /// un paquet d'un autre PID).
    fn packet_offset_of_second_pes() -> u64 {
        6 * 188
    }

    /// Source qui mémorise l'offset de fin maximal lu.
    struct Recording {
        inner: MemSource,
        max_end: AtomicU64,
    }

    impl ReadAt for Recording {
        fn len(&self) -> u64 {
            self.inner.len()
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            self.max_end
                .fetch_max(offset + buf.len() as u64, Ordering::SeqCst);
            self.inner.read_at(offset, buf)
        }
    }

    #[test]
    fn read_es_never_reads_past_the_end_packet() {
        let ts = stream();
        let chunks = live(&ts, PacketFormat::Ts188);
        let rec = Recording {
            inner: MemSource::new(ts),
            max_end: AtomicU64::new(0),
        };
        let mut buf = Vec::new();
        // Fin à skip = 0 : le paquet de fin n'est pas lu du tout.
        let end = chunks[6].0;
        assert_eq!(end.skip, 0);
        read_es(&rec, PacketFormat::Ts188, PID, chunks[0].0, end, &mut buf).unwrap();
        assert!(rec.max_end.load(Ordering::SeqCst) <= end.packet_offset);
        // Fin au milieu d'un paquet : ce paquet est lu en entier, pas le suivant.
        let end = EsPos {
            packet_offset: chunks[6].0.packet_offset,
            skip: 5,
        };
        rec.max_end.store(0, Ordering::SeqCst);
        read_es(&rec, PacketFormat::Ts188, PID, chunks[0].0, end, &mut buf).unwrap();
        assert!(rec.max_end.load(Ordering::SeqCst) <= end.packet_offset + 188);
    }

    #[test]
    fn read_es_rejects_oversized_au() {
        // Un PES de 33 Mio d'ES.
        let big = pes_bytes(Some(1), None, &vec![0xAB; MAX_AU_BYTES + 1000]);
        let data: Vec<u8> = pes_packets(PID, 0, &big, 184)
            .into_iter()
            .flatten()
            .collect();
        let src = MemSource::new(data);
        let first = EsPos {
            packet_offset: 0,
            skip: 0,
        };
        let far = EsPos {
            packet_offset: 1 << 40,
            skip: 0,
        };
        let mut buf = Vec::new();
        let err = read_es(&src, PacketFormat::Ts188, PID, first, far, &mut buf).unwrap_err();
        assert!(
            matches!(err, IoError::InvalidData("ts-es-read-au-too-large")),
            "{err:?}"
        );
        assert!(buf.len() <= MAX_AU_BYTES);
    }

    #[test]
    fn read_es_finishes_a_pes_header_despite_interleaved_pids() {
        // PES à en-tête sur 2 paquets, 5 paquets d'un autre PID entre P1 et P2.
        let pes = pes_bytes(Some(10), Some(5), &es(300, 8));
        let p = pes_packets(PID, 0, &pes, 10);
        let mut packets = vec![p[0]];
        packets.extend((0..5).map(|k| packet(0x200, false, k, None, &[k; 50])));
        packets.extend(&p[1..]);
        let data: Vec<u8> = packets.into_iter().flatten().collect();
        let chunks = live(&data, PacketFormat::Ts188);
        assert_eq!(
            chunks[0].0,
            EsPos {
                packet_offset: 0,
                skip: 0
            }
        );
        let (all, _) = positions(&chunks);
        assert_eq!(all, es(300, 8));
        let src = MemSource::new(data);
        let mut buf = Vec::new();
        let end = EsPos {
            packet_offset: 0,
            skip: 20,
        };
        read_es(&src, PacketFormat::Ts188, PID, chunks[0].0, end, &mut buf).unwrap();
        assert_eq!(buf, all[..20]);
        // En-tête qui ne se termine jamais dans la fenêtre : erreur, pas une plage courte.
        let mut lone = vec![pes_packets(PID, 0, &pes, 10)[0]];
        lone.extend((0..20).map(|k| packet(PID + 1, false, k, None, &[0; 50])));
        let data: Vec<u8> = lone.into_iter().flatten().collect();
        let src = MemSource::new(data);
        let start = EsPos {
            packet_offset: 0,
            skip: 0,
        };
        let err = read_es(&src, PacketFormat::Ts188, PID, start, end, &mut buf).unwrap_err();
        assert!(
            matches!(err, IoError::InvalidData("ts-es-read-header-unfinished")),
            "{err:?}"
        );
    }
}
