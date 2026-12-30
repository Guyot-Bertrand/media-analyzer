//! Assemblage des PES d'un PID : en-tête PES (PTS/DTS), octets d'ES, positions dans l'ES et
//! continuité des compteurs.
//!
//! # Positions dans l'ES (`EsPos`)
//!
//! `EsPos { packet_offset, skip }` désigne un octet d'ES : `packet_offset` est l'offset de l'octet
//! 0x47 d'un paquet TS du PID, `skip` le nombre d'octets d'ES qui le précèdent **dans la charge
//! de ce paquet** (l'en-tête PES n'est pas de l'ES et ne compte pas). Un début de PES dont
//! l'en-tête occupe tout le début de la charge a donc `skip = 0` sur son premier octet d'ES.
//!
//! - Le `pos` d'un [`EsChunk`] est la position de son premier octet ; l'octet `n` du chunk est
//!   à `EsPos { packet_offset, skip: pos.skip + n }`.
//! - Une position de fin à `skip == 0` désigne le début du paquet : ses octets sont exclus.
//! - `(P2, 0)` n'est jamais une position valide quand l'en-tête couvre P1 et P2 : ces octets
//!   sont `(P1, n)`.
//! - Cas particulier : quand l'en-tête PES est réparti sur plusieurs paquets, les octets d'ES
//!   du dernier de ces paquets sont ancrés au **premier** paquet du PES (celui qui porte le
//!   `PUSI`) avec `skip` compté à partir de 0 : rejouer depuis un paquet intermédiaire est
//!   impossible, car l'en-tête y est en cours.
//!
//! [`crate::read_es`] rejoue les paquets depuis `start.packet_offset` et renvoie les mêmes octets
//! que l'assemblage en direct.

use ma_core::{Family, Message, MessageSink, Param, Severity};

use crate::messages::{CC_GAP, PES_INVALID, SCRAMBLED};
use crate::scan::ScannedPacket;

const SUB_FAMILY: &str = "continuity";
/// Taille maximale d'un en-tête PES : 9 octets fixes et 255 de données facultatives.
const MAX_PES_HEADER: usize = 9 + 255;

/// Taille maximale d'une AU (32 Mio), comme en M1.
pub const MAX_AU_BYTES: usize = 32 * 1024 * 1024;

/// Position d'un octet d'ES (voir la documentation du module).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EsPos {
    /// Offset de l'octet 0x47 du paquet TS d'ancrage.
    pub packet_offset: u64,
    /// Octets d'ES qui précèdent, comptés depuis le début de la charge de ce paquet.
    pub skip: u16,
}

/// En-tête PES décodé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PesHeader {
    pub stream_id: u8,
    /// `PES_packet_length` déclaré (0 : non borné, fréquent pour la vidéo).
    pub packet_length: u16,
    pub pts: Option<u64>,
    pub dts: Option<u64>,
    /// `PTS_DTS_flags` = 01, valeur interdite (H.222.0 §2.4.3.7).
    pub forbidden_stamps: bool,
    /// `DSM_trick_mode_flag`.
    pub trick_mode: bool,
    /// Taille de l'en-tête (début de l'ES) en octets.
    pub header_len: usize,
}

/// Échec de décodage d'un en-tête PES.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PesError {
    #[error("préfixe 00 00 01 absent")]
    NoStartCode,
    #[error("en-tête PES tronqué")]
    Truncated,
}

/// Flux dont le PES porte l'en-tête facultatif (13818-1 tableau 2-21).
fn has_optional_header(stream_id: u8) -> bool {
    !matches!(
        stream_id,
        0xBC | 0xBE | 0xBF | 0xF0 | 0xF1 | 0xF2 | 0xF8 | 0xFF
    )
}

/// Horodatage de 33 bits sur 5 octets (marqueurs non vérifiés).
fn timestamp(b: &[u8]) -> Option<u64> {
    let b: &[u8; 5] = b.get(..5)?.try_into().ok()?;
    Some(
        u64::from(b[0] >> 1 & 7) << 30
            | u64::from(b[1]) << 22
            | u64::from(b[2] >> 1) << 15
            | u64::from(b[3]) << 7
            | u64::from(b[4] >> 1),
    )
}

/// Décode l'en-tête PES au début de `buf`.
///
/// # Errors
/// `NoStartCode` si le préfixe n'est pas `00 00 01`, `Truncated` si `buf` ne contient pas tout
/// l'en-tête. Des drapeaux PTS/DTS sans les octets correspondants (champ trop court) donnent
/// simplement des horodatages absents.
pub fn parse_pes_header(buf: &[u8]) -> Result<PesHeader, PesError> {
    // Le préfixe est jugé sur les octets déjà disponibles : un faux départ n'attend pas la suite.
    if buf.iter().zip([0u8, 0, 1]).any(|(&b, want)| b != want) {
        return Err(PesError::NoStartCode);
    }
    let [_, _, _, stream_id, len_hi, len_lo, ..] = *buf else {
        return Err(PesError::Truncated);
    };
    let packet_length = u16::from(len_hi) << 8 | u16::from(len_lo);
    if !has_optional_header(stream_id) {
        return Ok(PesHeader {
            stream_id,
            packet_length,
            pts: None,
            dts: None,
            forbidden_stamps: false,
            trick_mode: false,
            header_len: 6,
        });
    }
    let [_, flags, data_len, ..] = buf[6..] else {
        return Err(PesError::Truncated);
    };
    let header_len = 9 + usize::from(data_len);
    let data = buf.get(9..header_len).ok_or(PesError::Truncated)?;
    let (pts, dts) = match flags >> 6 {
        2 => (timestamp(data), None),
        3 => (timestamp(data), data.get(5..).and_then(timestamp)),
        _ => (None, None),
    };
    Ok(PesHeader {
        stream_id,
        packet_length,
        pts,
        dts,
        forbidden_stamps: flags >> 6 == 1,
        trick_mode: flags & 0x08 != 0,
        header_len,
    })
}

/// Début d'un PES.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PesStart {
    pub pts: Option<u64>,
    pub dts: Option<u64>,
    /// Voir [`PesHeader::forbidden_stamps`].
    pub forbidden_stamps: bool,
    pub trick_mode: bool,
    /// Offset du paquet TS qui porte le début du PES (`PUSI`).
    pub packet_offset: u64,
    pub packet_index: u64,
    /// `random_access_indicator` de ce paquet (faux sans champ d'adaptation).
    pub random_access: bool,
}

/// Octets d'ES d'un paquet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EsChunk<'a> {
    pub data: &'a [u8],
    /// Position du premier octet de `data`.
    pub pos: EsPos,
    /// Présent sur le premier chunk d'un PES (même si `data` est vide).
    pub pes_start: Option<PesStart>,
    /// Des octets ont été perdus (compteur, TEI, brouillage) entre le chunk précédent et celui-ci.
    pub gap_before: bool,
    /// Avec `gap_before` : numéro du 1er paquet reçu sur le PID après la perte.
    pub loss_packet: Option<u64>,
    /// Offset de ce paquet.
    pub loss_offset: Option<u64>,
    /// Avec `gap_before` : paquets perdus d'après le compteur (modulo 16), au moins ; `None` :
    /// nombre inconnu.
    pub lost_packets: Option<u8>,
    /// Le trou ne vient que de paquets embrouillés : rien n'est perdu, leur charge est illisible.
    pub scrambled: bool,
    /// Avec `gap_before` : des paquets embrouillés en sont, avec ou sans perte.
    pub unreadable: bool,
}

/// Octets d'ES reçus avant le premier début de PES, sans perte entre eux : la fin d'une image dont le début
/// n'est pas là, ou, après une perte, ce qu'on a d'images dont rien ne dit le nombre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) bytes: u64,
    /// Paquets qui les portent.
    pub(crate) packets: u32,
    /// 1er de ces paquets : offset et numéro.
    pub(crate) offset: u64,
    pub(crate) packet: u64,
    /// Fin du dernier, et son numéro.
    pub(crate) end: EsPos,
    pub(crate) last_packet: u64,
}

/// Phase d'un PES.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Avant le premier début de PES, ou PES abandonné : les paquets sont ignorés jusqu'au
    /// prochain `PUSI`.
    Skip,
    /// En-tête en cours de mise en tampon.
    Header,
    /// En-tête décodé : la charge est de l'ES.
    Data,
}

/// Ce qui reconnaît un paquet répété : `PUSI`, taille de la charge, et 32 octets pris à quatre endroits
/// de celle-ci (la garder entière coûterait une copie par paquet). Le champ d'adaptation n'y est pas :
/// un doublon peut porter un autre PCR (H.222.0 §2.4.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sample {
    pusi: bool,
    len: usize,
    parts: [[u8; 8]; 4],
}

impl Sample {
    #[inline]
    fn of(pkt: &ScannedPacket<'_>) -> Sample {
        let payload = pkt.packet.payload;
        let len = payload.len();
        let mut parts = [[0; 8]; 4];
        if len < 32 {
            let (room, _) = parts.as_flattened_mut().split_at_mut(len);
            room.copy_from_slice(payload);
        } else {
            for (part, at) in parts.iter_mut().zip([0, len / 3, 2 * len / 3, len - 8]) {
                if let Some(bytes) = payload.get(at..).and_then(<[u8]>::first_chunk) {
                    *part = *bytes;
                }
            }
        }
        Sample {
            pusi: pkt.packet.header.pusi,
            len,
            parts,
        }
    }
}

/// Assembleur de PES d'un PID : suit le compteur de continuité et sépare, paquet par paquet,
/// l'en-tête PES des octets d'ES.
///
/// Un en-tête PES peut s'étendre sur plusieurs paquets : il est mis en tampon jusqu'à être
/// décodable ([`parse_pes_header`] rend `Truncated` tant que le tampon est plus court que
/// l'en-tête annoncé). Un en-tête fait au plus `MAX_PES_HEADER` (9 + 255 = 264) octets : le
/// tampon ne dépasse donc jamais `MAX_PES_HEADER` octets plus la charge d'un paquet (184).
#[allow(clippy::struct_excessive_bools)] // faits indépendants du paquet précédent
pub struct PesAssembler {
    pid: u16,
    phase: Phase,
    last_cc: Option<u8>,
    /// Charge du paquet de `last_cc`.
    last: Option<Sample>,
    /// Le doublon admis après `last_cc` a déjà été vu.
    duplicate_seen: bool,
    /// Des octets ont été perdus depuis le dernier chunk renvoyé.
    gap: bool,
    /// Avec `gap` : 1er paquet reçu après la perte (charge lisible : ni TEI ni brouillage),
    /// même s'il ne porte pas d'octet d'ES (en-tête PES réparti, PES abandonné) : (numéro, offset).
    loss_packet: Option<(u64, u64)>,
    /// Avec `gap` : une cause au moins n'est pas l'embrouillage.
    real: bool,
    /// Avec `gap` : des paquets embrouillés en sont.
    unreadable: bool,
    /// Voir [`EsChunk::lost_packets`].
    lost_packets: Option<u8>,
    scrambled_reported: bool,
    header: Vec<u8>,
    /// Paquet qui porte le début du PES en cours d'en-tête : (offset, index).
    header_packet: (u64, u64, bool),
    /// Le PES ouvert avant la dernière jonction ([`PesAssembler::junction`]) a pu perdre sa fin :
    /// c'est le cas si le 1er paquet à charge utile qui suit le continue.
    cut: bool,
    /// Un début de PES a été reçu, même illisible, ou une jonction franchie : la tête est finie.
    started: bool,
    /// Voir [`PesAssembler::head`].
    head: Option<Box<(Head, Option<Head>)>>,
}

impl PesAssembler {
    #[must_use]
    pub fn new(pid: u16) -> Self {
        PesAssembler {
            pid,
            phase: Phase::Skip,
            last_cc: None,
            last: None,
            duplicate_seen: false,
            gap: false,
            loss_packet: None,
            real: false,
            unreadable: false,
            lost_packets: None,
            scrambled_reported: false,
            header: Vec::with_capacity(MAX_PES_HEADER + 184),
            header_packet: (0, 0, false),
            cut: false,
            started: false,
            head: None,
        }
    }

    /// Les octets reçus avant le premier début de PES, embrouillés exceptés, jusqu'à la première perte, puis
    /// après elle ; rendus une fois, quand le chunk qui ouvre ce PES l'est. La perte que porte ce chunk est
    /// située après le premier de ces octets.
    pub(crate) fn head(&mut self) -> Option<(Head, Option<Head>)> {
        self.head.take().map(|parts| *parts)
    }

    fn see_head(&mut self, pkt: &ScannedPacket<'_>) {
        let len = pkt.packet.payload.len();
        if len == 0 {
            return;
        }
        let empty = Head {
            bytes: 0,
            packets: 0,
            offset: pkt.offset,
            packet: pkt.index,
            end: EsPos {
                packet_offset: pkt.offset,
                skip: 0,
            },
            last_packet: pkt.index,
        };
        if self.head.is_none() {
            // Ce qui manque avant la tête n'est pas entre elle et le PES qui vient.
            (self.gap, self.real, self.unreadable) = (false, false, false);
            (self.loss_packet, self.lost_packets) = (None, None);
        }
        let lost = self.gap && self.real;
        let (head, tail) = &mut **self.head.get_or_insert_with(|| Box::new((empty, None)));
        let part = if lost {
            tail.get_or_insert(empty)
        } else {
            head
        };
        part.bytes += len as u64;
        part.packets = part.packets.saturating_add(1);
        part.end = EsPos {
            packet_offset: pkt.offset,
            skip: u16::try_from(len).unwrap_or(u16::MAX),
        };
        part.last_packet = pkt.index;
    }

    /// Assembleur qui reprend au milieu d'un PES (relecture à partir d'un paquet de données) :
    /// le premier paquet est de l'ES, sans historique de compteur.
    #[must_use]
    pub fn resuming(pid: u16) -> Self {
        PesAssembler {
            phase: Phase::Data,
            started: true,
            ..PesAssembler::new(pid)
        }
    }

    /// Jonction déclarée hors bande devant `pkt`, 1er paquet du PID qui la suit : l'historique du
    /// compteur est oublié (un compteur égal au dernier n'est pas un doublon) et le PES ouvert
    /// est clos ; plus rien n'est rendu avant le début du PES suivant. Un en-tête PES resté
    /// inachevé est signalé (`ts-pes-invalid`), sauf si c'est la perte qui le coupe.
    ///
    /// `lost` : des octets manquent devant la jonction (segment perdu). Un trou n'est noté que
    /// dans ce cas, et si le 1er paquet à charge utile continue un PES (celui d'avant a donc pu
    /// perdre sa fin) : une jonction saine n'abîme pas l'image qui la précède.
    pub fn junction(&mut self, pkt: &ScannedPacket<'_>, lost: bool, sink: &mut dyn MessageSink) {
        self.last_cc = None;
        self.duplicate_seen = false;
        (self.started, self.head) = (true, None);
        self.cut = lost && self.phase != Phase::Skip;
        if self.phase == Phase::Header {
            if !lost {
                sink.push(self.message(pkt, &PES_INVALID));
            }
            self.header.clear();
        }
        self.phase = Phase::Skip;
    }

    /// `pkt` répète le paquet d'avant : [`PesAssembler::push`] l'ignorera.
    #[must_use]
    pub fn repeats(&self, pkt: &ScannedPacket<'_>) -> bool {
        let h = &pkt.packet.header;
        h.pid == self.pid && h.afc & 1 != 0 && !h.tei && self.is_duplicate(h.cc, &Sample::of(pkt))
    }

    /// Un seul doublon est admis, et seulement s'il a la charge du paquet d'avant : après une perte de
    /// 16 n + 15 paquets, un autre paquet a le même compteur.
    fn is_duplicate(&self, cc: u8, sample: &Sample) -> bool {
        self.last_cc == Some(cc) && !self.duplicate_seen && self.last.as_ref() == Some(sample)
    }

    /// Perte constatée que le prochain chunk portera : numéro du 1er paquet reçu après elle.
    pub(crate) fn pending_loss(&self) -> Option<u64> {
        self.loss_packet.filter(|_| self.gap).map(|l| l.0)
    }

    /// Vrai tant qu'un en-tête PES attend la suite de ses octets.
    #[must_use]
    pub fn in_header(&self) -> bool {
        self.phase == Phase::Header
    }

    fn message(&self, pkt: &ScannedPacket<'_>, def: &'static ma_core::MsgDef) -> Message {
        Message::new(def, Severity::Warning, Family::Transport, SUB_FAMILY)
            .param("pid", Param::Pid(self.pid))
            .at(pkt.offset)
            .pid(self.pid)
    }

    /// Des octets sont perdus (`real`), ou illisibles : le PES dont l'en-tête n'est pas fini est
    /// abandonné.
    fn lose(&mut self, real: bool) {
        self.gap = true;
        self.real |= real;
        self.unreadable |= !real;
        if self.phase == Phase::Header {
            self.phase = Phase::Skip;
            self.header.clear();
        }
    }

    /// Traite un paquet ; renvoie ses octets d'ES s'il en porte. Les paquets d'un autre PID ou
    /// sans charge utile sont ignorés.
    ///
    /// - Compteur de continuité : un doublon unique (même charge) est ignoré ; un saut, ou un compteur
    ///   répété avec une autre charge, est un trou
    ///   (`gap_before` sur le chunk suivant, message `ts-cc-gap`), sauf avec
    ///   `discontinuity_indicator`. Le premier paquet n'a pas d'historique. Un paquet sans charge qui
    ///   porte cet indicateur donne au compteur sa nouvelle origine (H.222.0 §2.4.3.5).
    /// - `transport_error_indicator` : charge ignorée, trou, historique de compteur oublié.
    /// - Brouillage : charge ignorée, trou, message `ts-scrambled` une fois par PID.
    pub fn push<'a>(
        &mut self,
        pkt: &'a ScannedPacket<'a>,
        sink: &mut dyn MessageSink,
    ) -> Option<EsChunk<'a>> {
        let h = &pkt.packet.header;
        if h.pid != self.pid {
            return None;
        }
        let discontinuity = pkt.packet.adaptation.is_some_and(|a| a.discontinuity);
        if h.afc & 1 == 0 {
            // Sans charge : le compteur repart de celui de ce paquet, s'il avait une histoire.
            if discontinuity && !h.tei && self.last_cc.is_some() {
                (self.last_cc, self.last, self.duplicate_seen) = (Some(h.cc), None, false);
            }
            return None;
        }
        if h.tei {
            self.lose(true);
            self.last_cc = None;
            return None;
        }
        let sample = Sample::of(pkt);
        if self.is_duplicate(h.cc, &sample) {
            self.duplicate_seen = true;
            return None;
        }
        let repeated = self.last_cc == Some(h.cc) && self.last == Some(sample);
        match self.last_cc {
            // Même compteur que l'annonce sans charge : admis, comme dans `loss.rs`.
            Some(last) if self.last.is_none() && h.cc == last => {}
            Some(last) if !discontinuity && h.cc != (last + 1) & 0x0F => {
                sink.push(
                    self.message(pkt, &CC_GAP)
                        .param("expected", Param::UInt(u64::from((last + 1) & 0x0F)))
                        .param("got", Param::UInt(u64::from(h.cc))),
                );
                // Dans la tête, où toute perte ferait une entrée, une répétition n'en est pas une.
                if self.started || !repeated {
                    self.lose(true);
                }
                // Paquet répété plus d'une fois : il ne compte aucune perte.
                let n = h.cc.wrapping_sub(last + 1) & 0x0F;
                if !repeated {
                    self.lost_packets = Some(self.lost_packets.unwrap_or(0).saturating_add(n));
                }
            }
            _ => {}
        }
        if !repeated {
            self.duplicate_seen = false;
        }
        (self.last_cc, self.last) = (Some(h.cc), Some(sample));
        self.started |= h.pusi;
        if h.scrambling != 0 {
            if !self.scrambled_reported {
                self.scrambled_reported = true;
                sink.push(self.message(pkt, &SCRAMBLED));
            }
            self.lose(false);
            return None;
        }
        if std::mem::take(&mut self.cut) && !h.pusi {
            (self.gap, self.real) = (true, true);
        }
        // 1er paquet reçu après une perte (celui qui révèle une rupture de compteur compris).
        if self.gap {
            self.loss_packet.get_or_insert((pkt.index, pkt.offset));
        }
        let payload = pkt.packet.payload;
        if h.pusi {
            if self.phase == Phase::Header {
                // En-tête jamais terminé : le PES précédent est perdu.
                sink.push(self.message(pkt, &PES_INVALID));
                (self.gap, self.real) = (true, true);
                self.loss_packet.get_or_insert((pkt.index, pkt.offset));
            }
            self.header.clear();
            self.header.extend_from_slice(payload);
            let random_access = pkt.packet.adaptation.is_some_and(|a| a.random_access);
            self.header_packet = (pkt.offset, pkt.index, random_access);
            self.phase = Phase::Header;
            return self.decode_header(pkt, 0, sink);
        }
        match self.phase {
            Phase::Skip => {
                if !self.started {
                    self.see_head(pkt);
                }
                None
            }
            Phase::Header => {
                let before = self.header.len();
                self.header.extend_from_slice(payload);
                self.decode_header(pkt, before, sink)
            }
            Phase::Data => {
                let pos = EsPos {
                    packet_offset: pkt.offset,
                    skip: 0,
                };
                (!payload.is_empty()).then(|| self.chunk(payload, pos, None))
            }
        }
    }

    /// Chunk rendu, avec la perte constatée depuis le précédent.
    fn chunk<'a>(
        &mut self,
        data: &'a [u8],
        pos: EsPos,
        pes_start: Option<PesStart>,
    ) -> EsChunk<'a> {
        let gap_before = std::mem::take(&mut self.gap);
        let real = std::mem::take(&mut self.real);
        let loss = self.loss_packet.take();
        EsChunk {
            data,
            pos,
            pes_start,
            gap_before,
            loss_packet: loss.map(|l| l.0),
            loss_offset: loss.map(|l| l.1),
            lost_packets: self.lost_packets.take(),
            scrambled: gap_before && !real,
            unreadable: std::mem::take(&mut self.unreadable),
        }
    }

    /// Tente de décoder le tampon d'en-tête (`before` octets étaient déjà là avant ce paquet).
    fn decode_header<'a>(
        &mut self,
        pkt: &'a ScannedPacket<'a>,
        before: usize,
        sink: &mut dyn MessageSink,
    ) -> Option<EsChunk<'a>> {
        let parsed = match parse_pes_header(&self.header) {
            Err(PesError::Truncated) => return None,
            Ok(h) if h.packet_length == 0 || usize::from(h.packet_length) + 6 >= h.header_len => h,
            Ok(_) | Err(PesError::NoStartCode) => {
                sink.push(self.message(pkt, &PES_INVALID));
                self.phase = Phase::Skip;
                self.header.clear();
                (self.gap, self.real) = (true, true);
                return None;
            }
        };
        // Les octets d'ES sont la fin de la charge de ce paquet (l'en-tête finit ici : il
        // n'était pas complet avant).
        let es_len = self.header.len().saturating_sub(parsed.header_len);
        let payload = pkt.packet.payload;
        let data = payload.get(payload.len().checked_sub(es_len)?..)?;
        let (offset, index, random_access) = self.header_packet;
        self.phase = Phase::Data;
        self.header.clear();
        // Ancrage au paquet du PUSI si l'en-tête a commencé dans un paquet précédent.
        let packet_offset = if before == 0 { pkt.offset } else { offset };
        let pos = EsPos {
            packet_offset,
            skip: 0,
        };
        let start = PesStart {
            pts: parsed.pts,
            dts: parsed.dts,
            forbidden_stamps: parsed.forbidden_stamps,
            trick_mode: parsed.trick_mode,
            packet_offset: offset,
            packet_index: index,
            random_access,
        };
        Some(self.chunk(data, pos, Some(start)))
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]
mod tests {
    use super::*;
    use crate::messages::{CC_GAP, PES_INVALID, SCRAMBLED};
    use crate::packet::parse_packet;
    use crate::testutil::{AfSpec, packet, pes_bytes, pes_header, pes_packets};
    use ma_core::{Param, VecSink};
    use proptest::prelude::*;

    const PID: u16 = 0x100;

    /// Chunk possédé, pour comparer sans emprunt.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Got {
        data: Vec<u8>,
        pos: EsPos,
        start: Option<PesStart>,
        gap: bool,
    }

    /// Passe `packets` (consécutifs, 188 octets, offsets `i * 188`) à un assembleur neuf.
    pub(super) fn run(packets: &[[u8; 188]], sink: &mut VecSink) -> Vec<Got> {
        let mut asm = PesAssembler::new(PID);
        let mut out = Vec::new();
        for (i, raw) in packets.iter().enumerate() {
            let sp = ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet: parse_packet(raw).unwrap(),
            };
            if let Some(c) = asm.push(&sp, sink) {
                out.push(Got {
                    data: c.data.to_vec(),
                    pos: c.pos,
                    start: c.pes_start,
                    gap: c.gap_before,
                });
            }
        }
        out
    }

    fn es(n: usize, seed: u8) -> Vec<u8> {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed))
            .collect()
    }

    fn concat(chunks: &[Got]) -> Vec<u8> {
        chunks.iter().flat_map(|c| c.data.clone()).collect()
    }

    #[test]
    fn pes_header_pts_dts() {
        // PTS seul, valeur sur 33 bits.
        let pts = 0x1_2345_6789;
        let h = pes_header(0, Some(pts), None, 0);
        let got = parse_pes_header(&h).unwrap();
        assert_eq!(
            got,
            PesHeader {
                stream_id: 0xE0,
                packet_length: 0,
                pts: Some(pts),
                dts: None,
                forbidden_stamps: false,
                trick_mode: false,
                header_len: 14,
            }
        );
        // PTS et DTS, bourrage dans l'en-tête, octets d'ES derrière.
        let mut h = pes_header(0x1234, Some(90_000), Some(86_400), 3);
        h.extend([9, 9, 9]);
        let got = parse_pes_header(&h).unwrap();
        assert_eq!(
            (got.packet_length, got.pts, got.dts, got.header_len),
            (0x1234, Some(90_000), Some(86_400), 9 + 10 + 3)
        );
        // Ni PTS ni DTS.
        let got = parse_pes_header(&pes_header(0, None, None, 0)).unwrap();
        assert_eq!((got.pts, got.dts, got.header_len), (None, None, 9));
        // Flux sans en-tête facultatif (bourrage 0xBE) : 6 octets.
        let got = parse_pes_header(&[0, 0, 1, 0xBE, 0, 3, 0xFF, 0xFF, 0xFF]).unwrap();
        assert_eq!((got.stream_id, got.header_len, got.pts), (0xBE, 6, None));
        // Marqueurs de PTS déclarés mais données absentes : pas de PTS, pas d'erreur.
        let mut bad = vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 2, 0xAA, 0xBB];
        let got = parse_pes_header(&bad).unwrap();
        assert_eq!((got.pts, got.header_len), (None, 11));
        // Erreurs.
        assert_eq!(parse_pes_header(&[]), Err(PesError::Truncated));
        assert_eq!(
            parse_pes_header(&[0, 0, 1, 0xE0, 0]),
            Err(PesError::Truncated)
        );
        assert_eq!(parse_pes_header(&h[..13]), Err(PesError::Truncated));
        assert_eq!(parse_pes_header(&h[..8]), Err(PesError::Truncated));
        assert_eq!(
            parse_pes_header(&[0, 1, 1, 0xE0, 0, 0]),
            Err(PesError::NoStartCode)
        );
        assert_eq!(parse_pes_header(&[7]), Err(PesError::NoStartCode));
        bad[2] = 2;
        assert_eq!(parse_pes_header(&bad), Err(PesError::NoStartCode));
    }

    /// Relu à partir d'un paquet de données, un PES montre les mêmes pertes que lu depuis son début : un
    /// paquet répété plus d'une fois en est une.
    #[test]
    fn resuming_sees_what_indexing_saw() {
        let mut packets = pes_packets(PID, 0, &pes_bytes(Some(900), None, &es(900, 1)), 184);
        packets.insert(3, packets[2]);
        packets.insert(3, packets[2]);
        let gaps = |mut asm: PesAssembler, from: usize| -> Vec<(usize, bool)> {
            let mut sink = VecSink::default();
            (from..packets.len())
                .filter_map(|i| {
                    let sp = ScannedPacket {
                        offset: i as u64 * 188,
                        index: i as u64,
                        packet: parse_packet(&packets[i]).unwrap(),
                    };
                    asm.push(&sp, &mut sink).map(|c| (i, c.gap_before))
                })
                .collect()
        };
        let whole = gaps(PesAssembler::new(PID), 0);
        assert!(whole.iter().any(|g| g.1));
        assert_eq!(gaps(PesAssembler::resuming(PID), 1), whole[1..]);
    }

    #[test]
    fn single_packet_pes_gives_positions_in_es_bytes() {
        let a = es(500, 1);
        let b = es(100, 2);
        let mut packets = pes_packets(PID, 0, &pes_bytes(Some(900), Some(800), &a), 184);
        packets.extend(pes_packets(
            PID,
            packets.len() as u8,
            &pes_bytes(Some(1900), None, &b),
            184,
        ));
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        assert!(sink.messages.is_empty());
        assert_eq!(concat(&got), [a.clone(), b.clone()].concat());
        // Premier PES : en-tête de 19 octets, 165 octets d'ES dans le 1er paquet.
        assert_eq!(got[0].data.len(), 184 - 19);
        assert_eq!(
            got[0].pos,
            EsPos {
                packet_offset: 0,
                skip: 0
            }
        );
        assert_eq!(
            got[0].start,
            Some(PesStart {
                pts: Some(900),
                dts: Some(800),
                forbidden_stamps: false,
                trick_mode: false,
                packet_offset: 0,
                packet_index: 0,
                random_access: false
            })
        );
        assert_eq!(
            got[1].pos,
            EsPos {
                packet_offset: 188,
                skip: 0
            }
        );
        assert_eq!(got[1].start, None);
        // Début du second PES : paquet 3 (500 + 19 octets = 3 paquets).
        let second = &got[3];
        assert_eq!(
            second.pos,
            EsPos {
                packet_offset: 3 * 188,
                skip: 0
            }
        );
        assert_eq!(second.start.unwrap().packet_index, 3);
        assert_eq!(second.start.unwrap().pts, Some(1900));
        assert!(got.iter().all(|c| !c.gap));
    }

    #[test]
    fn pes_header_split_over_two_packets() {
        let body = es(300, 5);
        let pes = pes_bytes(Some(4242), Some(4000), &body);
        // 10 octets d'en-tête dans le 1er paquet (l'en-tête en compte 19), 9 dans le 2e.
        let packets = pes_packets(PID, 3, &pes, 10);
        assert_eq!(packets.len(), 3);
        let mut asm = PesAssembler::new(PID);
        let mut sink = VecSink::default();
        let sp0 = ScannedPacket {
            offset: 1000,
            index: 7,
            packet: parse_packet(&packets[0]).unwrap(),
        };
        assert!(
            asm.push(&sp0, &mut sink).is_none(),
            "en-tête incomplet : pas de chunk"
        );
        let sp1 = ScannedPacket {
            offset: 1188,
            index: 8,
            packet: parse_packet(&packets[1]).unwrap(),
        };
        let c1 = asm.push(&sp1, &mut sink).unwrap();
        assert_eq!(c1.data, &pes[19..10 + 184]);
        // Ancrage au paquet du PUSI (voir la doc du module), skip compté à partir de 0.
        assert_eq!(
            c1.pos,
            EsPos {
                packet_offset: 1000,
                skip: 0
            }
        );
        assert_eq!(
            c1.pes_start,
            Some(PesStart {
                pts: Some(4242),
                dts: Some(4000),
                forbidden_stamps: false,
                trick_mode: false,
                packet_offset: 1000,
                packet_index: 7,
                random_access: false
            })
        );
        let sp2 = ScannedPacket {
            offset: 1376,
            index: 9,
            packet: parse_packet(&packets[2]).unwrap(),
        };
        let c2 = asm.push(&sp2, &mut sink).unwrap();
        assert_eq!(
            c2.pos,
            EsPos {
                packet_offset: 1376,
                skip: 0
            }
        );
        assert_eq!(c2.pes_start, None);
        assert_eq!([c1.data, c2.data].concat(), body);
        assert!(sink.messages.is_empty());
    }

    #[test]
    fn pes_header_over_three_packets_is_bounded() {
        // 9 + 255 octets d'en-tête, répartis 5 + 184 + le reste : l'en-tête reste borné.
        let mut pes = pes_header(0, Some(1), None, 250);
        assert_eq!(pes.len(), 264);
        let body = es(40, 9);
        pes.extend(&body);
        let packets = pes_packets(PID, 0, &pes, 5);
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, body);
        assert_eq!(
            got[0].pos,
            EsPos {
                packet_offset: 0,
                skip: 0
            }
        );
        assert!(sink.messages.is_empty());
    }

    #[test]
    fn invalid_pes_header_is_reported_and_skipped() {
        let good = pes_packets(PID, 2, &pes_bytes(Some(1), None, &es(50, 1)), 184);
        // Début de PES sans préfixe 00 00 01, suivi d'une suite qui doit être ignorée.
        let mut junk = vec![packet(
            PID,
            true,
            0,
            None,
            &[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0, 1, 2],
        )];
        junk.push(packet(PID, false, 1, None, &[7; 184]));
        junk.extend(good);
        let mut sink = VecSink::default();
        let got = run(&junk, &mut sink);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, es(50, 1));
        assert!(got[0].gap, "le PES perdu précède le suivant");
        assert_eq!(sink.messages.len(), 1);
        let m = &sink.messages[0];
        assert_eq!(
            (m.id, m.pid, m.offset),
            (PES_INVALID.id, Some(PID), Some(0))
        );
        assert_eq!(m.params, vec![("pid", Param::Pid(PID))]);
        // packet_length incohérent avec l'en-tête : invalide aussi.
        let mut h = pes_header(3, Some(1), None, 0);
        h.extend([1, 2, 3]);
        let mut sink = VecSink::default();
        assert!(run(&pes_packets(PID, 0, &h, 184), &mut sink).is_empty());
        assert_eq!(sink.messages[0].id, PES_INVALID.id);
        // En-tête commencé puis interrompu par un nouveau début de PES.
        let mut packets = pes_packets(PID, 0, &pes_bytes(Some(1), None, &es(50, 1)), 6);
        packets.truncate(1);
        packets.extend(pes_packets(
            PID,
            1,
            &pes_bytes(Some(2), None, &es(20, 2)),
            184,
        ));
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, es(20, 2));
        assert!(got[0].gap);
        assert_eq!(sink.messages.len(), 1);
    }

    #[test]
    fn pusi_without_start_code_after_a_running_pes_is_a_gap() {
        let mut packets = pes_packets(PID, 0, &pes_bytes(Some(1), None, &es(300, 1)), 184);
        let n = packets.len() as u8;
        // Début de PES invalide pendant l'ES du premier, puis une suite et un PES valide.
        packets.push(packet(PID, true, n, None, &[0xAA; 184]));
        packets.push(packet(PID, false, n + 1, None, &[0xBB; 184]));
        packets.extend(pes_packets(
            PID,
            n + 2,
            &pes_bytes(Some(2), None, &es(40, 2)),
            184,
        ));
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        let all = concat(&got);
        assert_eq!(all, [es(300, 1), es(40, 2)].concat(), "aucun octet recollé");
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].id, PES_INVALID.id);
        let last = got.last().unwrap();
        assert!(last.gap && last.start.is_some());
        assert_eq!(got.iter().filter(|c| c.gap).count(), 1);
    }

    #[test]
    fn data_before_the_first_pes_start_is_ignored() {
        let mut packets = vec![packet(PID, false, 0, None, &[1; 184])];
        packets.extend(pes_packets(PID, 1, &pes_bytes(None, None, &es(30, 4)), 184));
        packets.push(packet(0x200, true, 0, None, &[1; 10]));
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, es(30, 4));
        assert!(!got[0].gap && sink.messages.is_empty());
    }

    /// Tête rendue une fois, au premier PES ouvert ; ni doublon, ni paquet embrouillé, ni octet d'un PES
    /// au début illisible.
    #[ma_trace::covers("LOST.PIC.02")]
    #[test]
    fn head_is_what_precedes_the_first_pes() {
        let tail = |cc| packet(PID, false, cc, None, &es(184, cc));
        let scrambled = |mut p: [u8; 188]| {
            p[3] |= 0x80;
            p
        };
        let pes = |cc| pes_packets(PID, cc, &pes_bytes(Some(1), None, &es(300, 4)), 184);
        let head_of = |packets: &[[u8; 188]]| {
            let mut asm = PesAssembler::new(PID);
            let mut heads = Vec::new();
            for (i, raw) in (0u64..).zip(packets) {
                let sp = ScannedPacket {
                    offset: i * 188,
                    index: i,
                    packet: parse_packet(raw).unwrap(),
                };
                let opens = asm
                    .push(&sp, &mut VecSink::default())
                    .is_some_and(|c| c.pes_start.is_some());
                if opens {
                    heads.push(asm.head().map(|(head, tail)| {
                        assert_eq!(tail, None);
                        head
                    }));
                }
            }
            heads
        };
        let want = Head {
            bytes: 2 * 184,
            packets: 2,
            offset: 0,
            packet: 0,
            end: EsPos {
                packet_offset: 2 * 188,
                skip: 184,
            },
            last_packet: 2,
        };
        let start = [tail(3), tail(3), tail(4)];
        assert_eq!(
            head_of(&[&start[..], &pes(5), &pes(7)].concat()),
            [Some(want), None]
        );
        assert_eq!(head_of(&pes(5)), [None]);
        let hidden = start.map(scrambled);
        assert_eq!(head_of(&[&hidden[..], &pes(5)].concat()), [None]);
        // Le premier début de PES est embrouillé : la suite est à lui.
        let mut first = pes(5);
        first[0] = scrambled(first[0]);
        assert_eq!(head_of(&[&first[..], &pes(7)].concat()), [None]);
        assert_eq!(
            head_of(&[&start[..], &first, &pes(7)].concat()),
            [Some(want)]
        );
    }

    /// Trois PES de 1000 octets d'ES (cc de 0 à 17 environ).
    fn three_pes() -> Vec<[u8; 188]> {
        let mut packets = Vec::new();
        for k in 0..3u8 {
            let cc = packets.len() as u8;
            packets.extend(pes_packets(
                PID,
                cc,
                &pes_bytes(Some(u64::from(k) * 3600), None, &es(1000, k)),
                184,
            ));
        }
        packets
    }

    #[test]
    fn lost_packet_marks_gap() {
        let packets = three_pes();
        let ccs: Vec<u8> = packets.iter().map(|p| p[3] & 0x0F).collect();
        // Retire le 3e paquet du 2e PES (indice 8, cc 8).
        let lost = 8;
        let mut cut = packets.clone();
        cut.remove(lost);
        let mut sink = VecSink::default();
        let got = run(&cut, &mut sink);
        assert_eq!(sink.messages.len(), 1, "{:?}", sink.messages);
        let m = &sink.messages[0];
        assert_eq!((m.id, m.pid), (CC_GAP.id, Some(PID)));
        let n = ccs[lost - 1];
        assert_eq!(
            m.params,
            vec![
                ("pid", Param::Pid(PID)),
                ("expected", Param::UInt(u64::from((n + 1) & 15))),
                ("got", Param::UInt(u64::from((n + 2) & 15))),
            ]
        );
        assert_eq!(
            m.offset,
            Some(lost as u64 * 188),
            "paquet qui révèle le trou"
        );
        // Seul le chunk qui suit le trou le signale.
        let flagged: Vec<usize> = got
            .iter()
            .enumerate()
            .filter(|(_, c)| c.gap)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(flagged.len(), 1);
        assert_eq!(got[flagged[0]].pos.packet_offset, lost as u64 * 188);
        // Les octets perdus sont ceux du paquet retiré, rien d'autre.
        let full = concat(&run(&packets, &mut VecSink::default()));
        assert_eq!(concat(&got).len(), full.len() - 184);

        // Doublon unique : ignoré, sans message ni trou ; données identiques.
        let mut dup = packets.clone();
        dup.insert(lost, packets[lost - 1]);
        let mut sink = VecSink::default();
        let got = run(&dup, &mut sink);
        assert!(sink.messages.is_empty());
        assert!(got.iter().all(|c| !c.gap));
        assert_eq!(concat(&got), full);

        // Doublon répété deux fois : le 3e exemplaire est un trou.
        let mut dup3 = packets.clone();
        dup3.insert(lost, packets[lost - 1]);
        dup3.insert(lost, packets[lost - 1]);
        let mut sink = VecSink::default();
        let got = run(&dup3, &mut sink);
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(got.iter().filter(|c| c.gap).count(), 1);

        // discontinuity_indicator : le saut de compteur n'est pas un trou (le paquet réécrit perd
        // 2 octets d'ES pour loger le champ d'adaptation).
        let mut disc = cut.clone();
        let af = AfSpec {
            discontinuity: true,
            ..AfSpec::default()
        };
        disc[lost] = packet(
            PID,
            false,
            cut[lost][3] & 0x0F,
            Some(af),
            &cut[lost][4..186],
        );
        let mut sink = VecSink::default();
        let got = run(&disc, &mut sink);
        assert!(sink.messages.is_empty(), "{:?}", sink.messages);
        assert!(got.iter().all(|c| !c.gap));
        assert_eq!(concat(&got).len(), full.len() - 184 - 2);
    }

    /// (numéro du paquet du chunk, `loss_packet`) de chaque chunk qui suit un trou.
    fn losses(packets: &[[u8; 188]]) -> Vec<(u64, Option<u64>)> {
        let mut asm = PesAssembler::new(PID);
        let mut out = Vec::new();
        for (i, raw) in (0u64..).zip(packets) {
            let sp = ScannedPacket {
                offset: i * 188,
                index: i,
                packet: parse_packet(raw).unwrap(),
            };
            if let Some(c) = asm.push(&sp, &mut VecSink::default()) {
                assert_eq!(c.gap_before, c.loss_packet.is_some());
                if c.gap_before {
                    out.push((i, c.loss_packet));
                }
            }
        }
        out
    }

    /// `loss_packet` : 1er paquet reçu sur le PID après le trou (charge lisible), même quand
    /// il ne porte pas d'octet d'ES.
    #[test]
    fn loss_packet_is_the_first_packet_received_after_the_gap() {
        // Rupture de compteur : le paquet qui la révèle.
        let mut cut = three_pes();
        cut.remove(8);
        assert_eq!(losses(&cut), [(8, Some(8))]);
        // TEI : le paquet suivant.
        let mut tei = three_pes();
        tei[8][1] |= 0x80;
        assert_eq!(losses(&tei), [(9, Some(9))]);
        // Deux paquets brouillés : le 1er lisible après eux.
        let mut scrambled = three_pes();
        for i in [8, 9] {
            scrambled[i][3] |= 0x80;
        }
        assert_eq!(losses(&scrambled), [(10, Some(10))]);
        // Dernier paquet d'un PES perdu ; le PES suivant a un en-tête sur deux paquets : le
        // paquet du PUSI est le 1er reçu, le chunk vient au suivant.
        let mut packets = pes_packets(PID, 0, &pes_bytes(Some(0), None, &es(400, 1)), 184);
        let cc = packets.len() as u8;
        packets.extend(pes_packets(
            PID,
            cc,
            &pes_bytes(Some(3600), None, &es(400, 2)),
            10,
        ));
        let pusi = packets.len() - 4;
        assert_eq!(packets[pusi][1] & 0x40, 0x40);
        packets.remove(pusi - 1);
        let pusi = (pusi - 1) as u64;
        assert_eq!(losses(&packets), [(pusi + 1, Some(pusi))]);
    }

    /// Une discontinuité annoncée par un paquet sans charge donne l'origine du compteur : la charge suivante
    /// y est contrôlée.
    #[test]
    fn announcement_without_payload_reanchors_the_counter() {
        let af = |discontinuity| {
            Some(AfSpec {
                discontinuity,
                ..AfSpec::default()
            })
        };
        let head = pes_bytes(Some(1), None, &es(100, 3));
        let data = es(184, 5);
        for (announced, next, gaps) in [(true, 10, 0), (true, 9, 0), (true, 12, 1), (false, 10, 1)]
        {
            let packets = [
                packet(PID, true, 4, None, &head),
                packet(PID, false, 9, af(announced), &[]),
                packet(PID, false, next, None, &data),
            ];
            let mut sink = VecSink::default();
            let got = run(&packets, &mut sink);
            assert_eq!(got.len(), 2, "{announced} {next}");
            assert_eq!(sink.messages.len(), gaps, "{announced} {next}");
        }
    }

    /// Compteur répété après une perte de 16 n + 15 paquets : pas un doublon, donc une perte.
    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn repeated_counter_with_another_payload_is_a_loss() {
        let mut packets = Vec::new();
        for k in 0..8u8 {
            let pes = pes_bytes(Some(u64::from(k) * 3600), None, &es(1000, k));
            packets.extend(pes_packets(PID, packets.len() as u8, &pes, 184));
        }
        let starts: Vec<usize> = (0..packets.len())
            .filter(|&i| packets[i][1] & 0x40 != 0)
            .collect();
        // Le paquet reçu après la perte ouvre un PES, puis en continue un.
        for next in [starts[4], starts[4] + 2] {
            let mut cut = packets.clone();
            cut.drain(next - 15..next);
            let first = next - 15;
            assert_eq!(cut[first][3] & 15, cut[first - 1][3] & 15);
            let mut sink = VecSink::default();
            let got = run(&cut, &mut sink);
            assert_eq!(sink.messages.len(), 1, "paquet {next}");
            assert_eq!(sink.messages[0].id, CC_GAP.id);
            let c = got
                .iter()
                .find(|c| c.pos.packet_offset == first as u64 * 188);
            let c = c.expect("paquet lu");
            assert!(c.gap && c.start.is_some() == (next == starts[4]));
            assert_eq!(got.iter().filter(|c| c.gap).count(), 1);
        }
        // Un vrai doublon reste ignoré, au PCR près (H.222.0 §2.4.3.3) ; `repeats` l'annonce.
        let af = |base| {
            Some(AfSpec {
                pcr: Some(ma_core::Pcr { base, ext: 0 }),
                ..AfSpec::default()
            })
        };
        let data = es(100, 3);
        let mut asm = PesAssembler::new(PID);
        let mut sink = VecSink::default();
        let head = pes_bytes(Some(1), None, &data);
        for (i, (raw, again)) in [
            (packet(PID, true, 4, af(1), &head), false),
            (packet(PID, true, 4, af(2), &head), true),
            (packet(PID, false, 5, None, &data), false),
            (packet(PID, true, 5, None, &data), false),
        ]
        .iter()
        .enumerate()
        {
            let sp = ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet: parse_packet(raw).unwrap(),
            };
            assert_eq!(asm.repeats(&sp), *again, "paquet {i}");
            let read = asm.push(&sp, &mut sink).is_some();
            assert!(!(*again && read), "paquet {i}");
        }
        assert_eq!(
            sink.messages.iter().filter(|m| m.id == CC_GAP.id).count(),
            1
        );
    }

    #[test]
    fn adaptation_only_packets_do_not_touch_the_counter() {
        let mut packets = pes_packets(PID, 0, &pes_bytes(Some(1), None, &es(400, 3)), 184);
        // Paquet sans charge (afc = 2) entre deux paquets : cc identique au précédent.
        let only_af = packet(
            PID,
            false,
            packets[0][3] & 0x0F,
            Some(AfSpec {
                pcr: Some(ma_core::Pcr { base: 5, ext: 0 }),
                ..AfSpec::default()
            }),
            &[],
        );
        assert_eq!(only_af[3] >> 4 & 3, 2);
        packets.insert(1, only_af);
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        assert!(sink.messages.is_empty());
        assert_eq!(concat(&got), es(400, 3));
    }

    #[test]
    fn tei_packet_is_a_gap_not_data() {
        let mut packets = three_pes();
        packets[8][1] |= 0x80;
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        let full = concat(&run(&three_pes(), &mut VecSink::default()));
        assert_eq!(concat(&got).len(), full.len() - 184);
        assert_eq!(got.iter().filter(|c| c.gap).count(), 1);
        assert!(
            sink.messages.is_empty(),
            "le compteur reste cohérent : pas de ts-cc-gap"
        );
    }

    #[test]
    fn scrambled_payload_is_a_gap_not_data() {
        let mut packets = three_pes();
        for i in [8, 9] {
            packets[i][3] |= 0x80;
        }
        let mut sink = VecSink::default();
        let got = run(&packets, &mut sink);
        let full = concat(&run(&three_pes(), &mut VecSink::default()));
        assert_eq!(concat(&got).len(), full.len() - 2 * 184);
        assert_eq!(got.iter().filter(|c| c.gap).count(), 1);
        // Un seul message pour le PID, et le compteur reste suivi.
        assert_eq!(sink.messages.len(), 1);
        let m = &sink.messages[0];
        assert_eq!((m.id, m.pid), (SCRAMBLED.id, Some(PID)));
        assert_eq!(m.params, vec![("pid", Param::Pid(PID))]);
        // Un en-tête de PES brouillé n'est pas décodé : tout ce PES est ignoré.
        let mut head = three_pes();
        head[0][3] |= 0x80;
        let mut sink = VecSink::default();
        let got = run(&head, &mut sink);
        assert_eq!(concat(&got), [es(1000, 1), es(1000, 2)].concat());
        assert!(got[0].gap);
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].id, SCRAMBLED.id);
    }

    #[test]
    fn other_pids_are_ignored() {
        let mut sink = VecSink::default();
        let other = [packet(
            0x200,
            true,
            0,
            None,
            &pes_bytes(Some(1), None, &[1; 100]),
        )];
        assert!(run(&other, &mut sink).is_empty());
    }

    proptest! {
        #[ma_trace::covers("SYN.ROBUST.01")]
        #[test]
        fn pes_assembler_never_panics(
            packets in prop::collection::vec(
                (any::<bool>(), any::<bool>(), 0u8..16, 0u8..4, 0u8..4, prop::collection::vec(any::<u8>(), 0..184), any::<bool>()),
                0..60,
            ),
            starts in prop::collection::vec(any::<bool>(), 0..60),
        ) {
            let mut asm = PesAssembler::new(PID);
            let mut sink = VecSink::default();
            let mut total_in = 0usize;
            let mut total_out = 0usize;
            for (i, (tei, pusi, cc, scr, afc, payload, valid_pes)) in packets.iter().enumerate() {
                let mut body = Vec::new();
                if *valid_pes && starts.get(i).copied().unwrap_or(false) {
                    body.extend(pes_header(0, Some(77), None, usize::from(*cc) % 3));
                }
                body.extend(payload);
                let mut raw = packet(PID, *pusi, *cc, None, &body);
                raw[1] |= u8::from(*tei) << 7;
                raw[3] = raw[3] & 0x0F | scr << 6 | afc << 4;
                // Champ d'adaptation éventuellement invalide : ignoré par le scanner réel.
                let Ok(parsed) = parse_packet(&raw) else { continue };
                let sp = ScannedPacket { offset: i as u64 * 188, index: i as u64, packet: parsed };
                total_in += sp.packet.payload.len();
                if let Some(c) = asm.push(&sp, &mut sink) {
                    total_out += c.data.len();
                    prop_assert!(c.data.len() <= sp.packet.payload.len());
                }
            }
            prop_assert!(total_out <= total_in);
        }
    }
}
