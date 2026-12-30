//! Amputations d'un TS, et carte naïve de ses images.
//!
//! [`picture_map`] dit de quels paquets est faite chaque image d'un flux intact ; les autres
//! fonctions en retirent, coupent ou embrouillent. Un test compare ensuite l'index du flux abîmé à la
//! carte du flux intact.
//!
//! Le lecteur de ce module est écrit d'après H.222.0, H.264, H.265 et H.262, sans rien reprendre de
//! `ma-ts` ni de `ma-es` : il sert à les vérifier. Il est fait pour des flux **sains**, en paquets de
//! 188 octets synchronisés dès le 1er octet, et panique sur ce qu'il ne sait pas lire. Un paquet est
//! désigné par son rang dans le fichier, à partir de 0.

use std::collections::{BTreeMap, BTreeSet};

use ma_core::{Codec, StampFlags};

use crate::ts_time::{WRAP, layout, read_ts};
use crate::tstd_mux::{TestAu, TstdMux};

const PACKET: usize = 188;

/// Image d'un flux intact, en ordre de décodage. Une paire de champs MPEG-2 fait une image, aux
/// horodatages du premier champ ; en H.264, une access unit fait toujours une image (les champs n'y
/// sont pas reconnus).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcePicture {
    /// Rang de décodage, à partir de 0.
    pub decode: u32,
    /// Rang de présentation (ordre des PTS), à partir de 0.
    pub pres: u32,
    /// 90 kHz, déroulé : les horodatages d'après le retour à zéro de 33 bits continuent de croître.
    pub pts: i64,
    /// Comme `pts`, dont il a la valeur quand le PES ne porte pas de DTS.
    pub dts: i64,
    /// `I`, `P` ou `B` : type de la première tranche (du premier champ).
    pub kind: char,
    /// L'image peut servir de référence.
    pub reference: bool,
    /// Paquets du PID qui portent au moins un octet de l'image ou de l'en-tête du PES qu'elle ouvre
    /// ou continue. Un paquet à cheval sur deux images est dans les deux listes.
    pub packets: Vec<u64>,
    /// Paquet où commence le code de début (`00 00 01`) de la première tranche.
    pub first_slice: u64,
}

/// Paquets de `ts`, avec leur rang.
fn packets(ts: &[u8]) -> impl Iterator<Item = (u64, &[u8; PACKET])> {
    let (packets, rest) = ts.as_chunks::<PACKET>();
    assert!(rest.is_empty(), "TS : fin au milieu d'un paquet");
    (0u64..).zip(packets).inspect(|(n, p)| {
        assert_eq!(p[0], 0x47, "paquet {n} : synchronisation absente");
    })
}

fn pid_of(p: &[u8]) -> u16 {
    u16::from_be_bytes([p[1] & 0x1F, p[2]])
}

fn starts_unit(p: &[u8]) -> bool {
    p[1] & 0x40 != 0
}

fn has_payload(p: &[u8]) -> bool {
    p[3] & 0x10 != 0
}

fn payload(p: &[u8]) -> &[u8] {
    if has_payload(p) {
        &p[layout(p).0..]
    } else {
        &[]
    }
}

/// Section PSI entière, et les paquets qui la portent.
struct Section {
    packets: Vec<u64>,
    bytes: Vec<u8>,
}

/// Sections de `pid` finies avant le paquet `end` : une au plus par paquet qui en commence.
fn sections(ts: &[u8], pid: u16, end: u64) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    let mut open: Option<Section> = None;
    for (n, p) in packets(ts).filter(|(n, p)| *n < end && pid_of(p.as_slice()) == pid) {
        let mut data = payload(p);
        if data.is_empty() {
            continue;
        }
        if starts_unit(p) {
            data = &data[1 + usize::from(data[0])..];
            open = Some(Section {
                packets: Vec::new(),
                bytes: Vec::new(),
            });
        }
        let Some(s) = &mut open else { continue };
        s.packets.push(n);
        s.bytes.extend(data);
        if s.bytes.len() < 3 {
            continue;
        }
        let len = 3 + usize::from(u16::from_be_bytes([s.bytes[1] & 0x0F, s.bytes[2]]));
        if s.bytes.len() >= len {
            s.bytes.truncate(len);
            out.extend(open.take());
        }
    }
    out
}

/// PID des PMT que déclare une section de PAT.
fn pmt_pids(pat: &Section) -> Vec<u16> {
    let body = &pat.bytes[8..pat.bytes.len() - 4];
    body.as_chunks::<4>()
        .0
        .iter()
        .filter(|e| e[..2] != [0, 0])
        .map(|e| u16::from_be_bytes([e[2] & 0x1F, e[3]]))
        .collect()
}

/// Codec de la vidéo `pid`, d'après la première PMT qui la déclare.
fn codec_of(ts: &[u8], pid: u16) -> Codec {
    let pmts: BTreeSet<u16> = sections(ts, 0, u64::MAX)
        .iter()
        .flat_map(pmt_pids)
        .collect();
    for pmt in pmts.iter().flat_map(|&p| sections(ts, p, u64::MAX)) {
        let b = &pmt.bytes[..pmt.bytes.len() - 4];
        let length = |at: usize| usize::from(u16::from_be_bytes([b[at] & 0x0F, b[at + 1]]));
        let mut at = 12 + length(10);
        while at + 5 <= b.len() {
            if u16::from_be_bytes([b[at + 1] & 0x1F, b[at + 2]]) == pid {
                return match b[at] {
                    0x01 | 0x02 => Codec::Mpeg2,
                    0x1B => Codec::H264,
                    0x24 => Codec::Hevc,
                    other => panic!("PID {pid:#x} : stream_type {other:#x} non géré"),
                };
            }
            at += 5 + length(at + 3);
        }
    }
    panic!("PID {pid:#x} : déclaré par aucune PMT");
}

/// Flux élémentaire d'un PID et ce qui le relie à ses paquets.
struct Stream {
    es: Vec<u8>,
    /// Par paquet à charge utile : son rang et le rang de son premier octet d'ES (celui de l'octet
    /// suivant s'il ne porte que de l'en-tête PES).
    spans: Vec<(u64, usize)>,
    /// Par PES : rang de son premier octet d'ES, PTS et DTS (33 bits).
    pes: Vec<(usize, Option<(i64, i64)>)>,
}

/// Longueur de l'en-tête d'un PES vidéo, s'il est en entier dans `pes`.
fn pes_header_len(pes: &[u8]) -> Option<usize> {
    assert!(pes.starts_with(&[0, 0, 1]), "PES sans code de début");
    let len = 9 + usize::from(*pes.get(8)?);
    (len <= pes.len()).then_some(len)
}

fn stream(ts: &[u8], pid: u16) -> Stream {
    // Charges de chaque PES, par paquet.
    let mut units: Vec<Vec<(u64, &[u8])>> = Vec::new();
    for (n, p) in packets(ts).filter(|(_, p)| pid_of(p.as_slice()) == pid && has_payload(*p)) {
        if starts_unit(p) {
            units.push(Vec::new());
        }
        // Avant le premier début de PES, rien n'est lisible.
        if let Some(u) = units.last_mut() {
            u.push((n, payload(p)));
        }
    }
    let mut out = Stream {
        es: Vec::new(),
        spans: Vec::new(),
        pes: Vec::new(),
    };
    for unit in units {
        let bytes: Vec<u8> = unit.iter().flat_map(|(_, b)| b.iter().copied()).collect();
        let mut header = pes_header_len(&bytes).expect("en-tête PES coupé");
        let stamps = match bytes[7] >> 6 {
            2 => Some((read_ts(&bytes[9..14]), read_ts(&bytes[9..14]))),
            3 => Some((read_ts(&bytes[9..14]), read_ts(&bytes[14..19]))),
            _ => None,
        };
        out.pes.push((out.es.len(), stamps));
        for (n, b) in unit {
            let skipped = header.min(b.len());
            header -= skipped;
            out.spans.push((n, out.es.len()));
            out.es.extend(&b[skipped..]);
        }
    }
    out
}

impl Stream {
    /// Paquets qui portent les octets `from..to`, ou l'en-tête d'un PES qui y commence.
    fn packets(&self, from: usize, to: usize) -> Vec<u64> {
        let ends = self.spans.iter().skip(1).map(|s| s.1);
        self.spans
            .iter()
            .zip(ends.chain([self.es.len()]))
            .filter(|&(&(_, a), b)| a < to && (b > from || (a == b && a >= from)))
            .map(|(s, _)| s.0)
            .collect()
    }

    /// Paquet qui porte l'octet `at`.
    fn packet_at(&self, at: usize) -> u64 {
        self.spans[self.spans.partition_point(|s| s.1 <= at) - 1].0
    }
}

/// Lecteur de bits d'un début de NAL, octets d'échappement retirés.
struct Bits {
    bytes: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(nal: &[u8]) -> Bits {
        let mut bytes: Vec<u8> = Vec::new();
        let mut zeros = 0;
        for &b in nal.iter().take(64) {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            bytes.push(b);
        }
        Bits { bytes, at: 0 }
    }

    fn u(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |v, _| {
            let bit = (self.bytes[self.at / 8] >> (7 - self.at % 8)) & 1;
            self.at += 1;
            v << 1 | u32::from(bit)
        })
    }

    fn ue(&mut self) -> u32 {
        let mut zeros = 0;
        while self.u(1) == 0 {
            zeros += 1;
        }
        (1 << zeros) - 1 + self.u(zeros)
    }
}

/// Ce qu'une unité du flux fait au découpage en access units.
enum Role {
    /// Ouvre une access unit si la précédente a déjà une tranche.
    Opens,
    /// Première tranche d'une image : ouvre une access unit dans le même cas.
    FirstSlice,
    /// Tranche MPEG-2, dont l'en-tête d'image est à part.
    Mpeg2Slice,
    Other,
}

/// Rôle de l'unité qui commence par `nal`, juste après `00 00 01`.
fn role(codec: Codec, nal: &[u8]) -> Role {
    let first = |at: usize| nal.get(at).is_some_and(|b| b & 0x80 != 0);
    match (codec, nal[0]) {
        (Codec::H264, b) => match b & 0x1F {
            // `first_mb_in_slice` = 0.
            1 | 2 | 5 if first(1) => Role::FirstSlice,
            6..=9 | 14..=18 => Role::Opens,
            _ => Role::Other,
        },
        (Codec::Hevc, b) => match (b >> 1) & 0x3F {
            // `first_slice_segment_in_pic_flag`.
            0..=31 if first(2) => Role::FirstSlice,
            32..=35 | 39 | 41..=44 | 48..=55 => Role::Opens,
            _ => Role::Other,
        },
        (Codec::Mpeg2, 0x00 | 0xB3 | 0xB8) => Role::Opens,
        (Codec::Mpeg2, 0x01..=0xAF) => Role::Mpeg2Slice,
        (Codec::Mpeg2, _) => Role::Other,
    }
}

/// Access unit en cours de lecture. Les rangs sont ceux des octets d'ES.
#[derive(Debug, Default)]
struct Unit {
    start: usize,
    /// Octet dont le PES donne les horodatages (H.222.0 §2.4.3.7) : le premier de l'access unit, ou
    /// en MPEG-2 le code de début d'image.
    anchor: usize,
    first_slice: Option<usize>,
    kind: Option<char>,
    reference: bool,
    /// `picture_structure` MPEG-2 : 1 champ haut, 2 champ bas, 3 image entière.
    structure: u8,
}

/// Type et rôle de référence de l'image dont `nal` est la première tranche ; `extra_bits` :
/// `num_extra_slice_header_bits` de chaque PPS HEVC.
fn slice_facts(codec: Codec, nal: &[u8], extra_bits: &BTreeMap<u32, u32>) -> (char, bool) {
    if codec == Codec::H264 {
        let mut b = Bits::new(&nal[1..]);
        b.ue();
        let kind = match b.ue() % 5 {
            0 | 3 => 'P',
            1 => 'B',
            _ => 'I',
        };
        return (kind, nal[0] & 0x60 != 0);
    }
    let kind = (nal[0] >> 1) & 0x3F;
    let mut b = Bits::new(&nal[2..]);
    b.u(1);
    if (16..=23).contains(&kind) {
        b.u(1); // no_output_of_prior_pics_flag
    }
    let pps = b.ue();
    b.u(extra_bits[&pps]);
    let picture = match b.ue() {
        0 => 'B',
        1 => 'P',
        _ => 'I',
    };
    // Sous 16, les types pairs sont ceux des images qui ne servent pas de référence.
    (picture, kind >= 16 || kind % 2 == 1)
}

/// Access units à tranche de `s`, dans l'ordre du flux.
fn units(s: &Stream, codec: Codec) -> Vec<Unit> {
    let es = &s.es;
    let mut out: Vec<Unit> = Vec::new();
    let mut open: Option<Unit> = None;
    let mut extra_bits = BTreeMap::new();
    let mut at = 0;
    while at + 3 < es.len() {
        if es[at..at + 3] != [0, 0, 1] {
            at += 1;
            continue;
        }
        let nal = &es[at + 3..];
        let role = role(codec, nal);
        if matches!(role, Role::Opens | Role::FirstSlice)
            && open.as_ref().is_none_or(|u| u.first_slice.is_some())
        {
            // `zero_byte` est à l'access unit qu'il précède, sauf s'il finit un autre PES.
            let zero = at > 0 && es[at - 1] == 0 && !s.pes.iter().any(|p| p.0 == at);
            let start = at - usize::from(zero);
            out.extend(open.replace(Unit {
                start,
                anchor: start,
                ..Unit::default()
            }));
        }
        if let Some(u) = &mut open {
            match (role, codec) {
                (Role::FirstSlice, _) => {
                    let (kind, reference) = slice_facts(codec, nal, &extra_bits);
                    (u.kind, u.reference) = (Some(kind), reference);
                    u.first_slice = Some(at);
                }
                (Role::Mpeg2Slice, _) => {
                    u.first_slice.get_or_insert(at);
                }
                (Role::Opens, Codec::Mpeg2) if nal[0] == 0 => {
                    let kind = match (nal[2] >> 3) & 7 {
                        1 => 'I',
                        2 => 'P',
                        3 => 'B',
                        other => panic!("picture_coding_type {other}"),
                    };
                    (u.kind, u.reference) = (Some(kind), kind != 'B');
                    (u.anchor, u.structure) = (at, 3);
                }
                (Role::Other, Codec::Mpeg2) if nal[0] == 0xB5 && nal[1] >> 4 == 8 => {
                    u.structure = nal[3] & 3;
                }
                (Role::Opens, Codec::Hevc) if (nal[0] >> 1) & 0x3F == 34 => {
                    let mut b = Bits::new(&nal[2..]);
                    let id = b.ue();
                    b.ue();
                    b.u(2);
                    extra_bits.insert(id, b.u(3));
                }
                _ => {}
            }
        }
        at += 3;
    }
    out.extend(open.filter(|u| u.first_slice.is_some()));
    out
}

/// Valeur déroulée de l'horodatage `raw` (33 bits) la plus proche de `near`.
fn unroll(raw: i64, near: i64) -> i64 {
    raw + (near - raw + WRAP / 2).div_euclid(WRAP) * WRAP
}

/// Horodatages déroulés des images dont `raw` dit ce que portent les PES. Une image sans horodatage
/// est placée entre ses voisines, à pas égaux : possible seulement si décodage et présentation sont
/// dans le même ordre.
fn unrolled(raw: &[Option<(i64, i64)>]) -> Vec<(i64, i64)> {
    let mut known: Vec<(usize, i64, i64)> = Vec::new();
    for (i, &stamps) in raw.iter().enumerate() {
        let Some((pts, dts)) = stamps else { continue };
        let dts = unroll(dts, known.last().map_or(dts, |k| k.2));
        known.push((i, unroll(pts, dts), dts));
    }
    if known.len() == raw.len() {
        return known.iter().map(|k| (k.1, k.2)).collect();
    }
    assert!(
        known.len() >= 2 && known[0].0 == 0,
        "trop peu d'horodatages pour déduire les autres"
    );
    let delay = known[0].1 - known[0].2;
    assert!(
        known.iter().all(|k| k.1 - k.2 == delay),
        "images réordonnées sans horodatage : PTS impossible à déduire"
    );
    (0..raw.len())
        .map(|i| {
            // Les deux images datées qui encadrent `i`, ou les deux dernières.
            let next = known.partition_point(|k| k.0 <= i).min(known.len() - 1);
            let ((a, _, from), (b, _, to)) = (known[next - 1], known[next]);
            let whole = |n: usize| i64::try_from(n).expect("rang hors de i64");
            let dts = from + (to - from) * (whole(i) - whole(a)) / (whole(b) - whole(a));
            (dts + delay, dts)
        })
        .collect()
}

/// Images de la vidéo `pid` d'un flux intact, en ordre de décodage.
///
/// # Panics
/// Si le flux n'est pas sain ou sort de ce que ce lecteur connaît (voir le module).
#[must_use]
pub fn picture_map(ts: &[u8], pid: u16) -> Vec<SourcePicture> {
    let s = stream(ts, pid);
    let units = units(&s, codec_of(ts, pid));
    // Un PES date la première access unit qui y commence.
    let mut stamps = vec![None; units.len()];
    for (k, &(from, value)) in s.pes.iter().enumerate() {
        let to = s.pes.get(k + 1).map_or(s.es.len(), |p| p.0);
        let i = units.partition_point(|u| u.anchor < from);
        if units.get(i).is_some_and(|u| u.anchor < to) {
            stamps[i] = value;
        }
    }
    // Images : (première access unit, fin dans l'ES), la paire de champs réunie.
    let mut pictures: Vec<(usize, usize)> = Vec::new();
    let mut lone_field = false;
    for (i, u) in units.iter().enumerate() {
        let end = units.get(i + 1).map_or(s.es.len(), |n| n.start);
        let field = matches!(u.structure, 1 | 2);
        let second = lone_field && field && {
            let first = &units[i - 1];
            first.structure != u.structure
                && (first.kind == u.kind || (first.kind, u.kind) == (Some('I'), Some('P')))
        };
        match pictures.last_mut() {
            Some(p) if second => p.1 = end,
            _ => pictures.push((i, end)),
        }
        lone_field = field && !second;
    }
    let raw: Vec<_> = pictures.iter().map(|p| stamps[p.0]).collect();
    let times = unrolled(&raw);
    let mut shown: Vec<i64> = times.iter().map(|t| t.0).collect();
    shown.sort_unstable();
    let rank = |n: usize| u32::try_from(n).expect("trop d'images");
    pictures
        .iter()
        .zip(&times)
        .enumerate()
        .map(|(decode, (&(i, end), &(pts, dts)))| {
            let u = &units[i];
            SourcePicture {
                decode: rank(decode),
                pres: rank(shown.partition_point(|&p| p < pts)),
                pts,
                dts,
                kind: u.kind.expect("tranche sans en-tête d'image"),
                reference: u.reference,
                packets: s.packets(u.start, end),
                first_slice: s.packet_at(u.first_slice.expect("filtré par `units`")),
            }
        })
        .collect()
}

/// `ts` sans les paquets que `keep` refuse (rang, paquet).
fn retain(ts: &[u8], keep: impl Fn(u64, &[u8]) -> bool) -> Vec<u8> {
    packets(ts)
        .filter(|(n, p)| keep(*n, p.as_slice()))
        .flat_map(|(_, p)| *p)
        .collect()
}

/// Retire des paquets, sans retoucher les compteurs : la perte se voit.
///
/// # Panics
/// Si `ts` n'est pas fait de paquets de 188 octets synchronisés.
#[must_use]
pub fn drop_packets(ts: &[u8], packets: &[u64]) -> Vec<u8> {
    let gone: BTreeSet<u64> = packets.iter().copied().collect();
    retain(ts, |n, _| !gone.contains(&n))
}

/// Flux à partir du paquet `packet`, précédé de la dernière PAT finie avant lui et des dernières PMT
/// des programmes qu'elle déclare. La suite n'est pas touchée : ce sont les compteurs des tables
/// remises qui sont recalés sur elle. Une table absente avant la coupe n'est pas remise.
///
/// # Panics
/// Si `ts` n'est pas fait de paquets de 188 octets synchronisés, ou si `packet` est après la fin.
#[must_use]
pub fn cut_before(ts: &[u8], packet: u64) -> Vec<u8> {
    let rest = cut_before_raw(ts, packet);
    let mut out = Vec::new();
    let Some(pat) = sections(ts, 0, packet).pop() else {
        return rest;
    };
    let mut tables = vec![(0, pat.packets.clone())];
    for pid in pmt_pids(&pat) {
        if let Some(pmt) = sections(ts, pid, packet).pop() {
            tables.push((pid, pmt.packets));
        }
    }
    for (pid, list) in tables {
        let mut copies: Vec<[u8; PACKET]> = packets(ts)
            .filter(|(n, _)| list.contains(n))
            .map(|(_, p)| *p)
            .collect();
        if let Some((_, next)) = packets(&rest).find(|(_, p)| pid_of(p.as_slice()) == pid) {
            // Un paquet sans charge utile répète le compteur du précédent.
            let mut cc = next[3].wrapping_add(u8::from(!has_payload(next)));
            for p in copies.iter_mut().rev() {
                cc = cc.wrapping_sub(1);
                p[3] = (p[3] & 0xF0) | (cc & 0x0F);
            }
        }
        out.extend(copies.into_iter().flatten());
    }
    out.extend(rest);
    out
}

/// Flux à partir du paquet `packet`, sans rien remettre devant.
///
/// # Panics
/// Si `packet` est après la fin.
#[must_use]
pub fn cut_before_raw(ts: &[u8], packet: u64) -> Vec<u8> {
    let at = usize::try_from(packet).expect("rang hors de usize") * PACKET;
    ts[at..].to_vec()
}

/// Marque des paquets comme embrouillés (`transport_scrambling_control` = 2), charge inchangée.
///
/// # Panics
/// Si un paquet est après la fin.
pub fn scramble(ts: &mut [u8], packets: &[u64]) {
    for &n in packets {
        let at = usize::try_from(n).expect("rang hors de usize") * PACKET;
        ts[at + 3] = (ts[at + 3] & 0x3F) | 0x80;
    }
}

/// Retire les paquets de PMT d'avant `packet`. La PAT reste ; les paquets suivants avancent d'autant.
///
/// # Panics
/// Si `ts` n'est pas fait de paquets de 188 octets synchronisés.
#[must_use]
pub fn pmt_after(ts: &[u8], packet: u64) -> Vec<u8> {
    let pmts: BTreeSet<u16> = sections(ts, 0, u64::MAX)
        .iter()
        .flat_map(pmt_pids)
        .collect();
    retain(ts, |n, p| n >= packet || !pmts.contains(&pid_of(p)))
}

/// Première PMT juste après le paquet `packet` : la dernière reçue avant lui y est déplacée, les autres
/// sont retirées. La PAT reste.
///
/// # Panics
/// Si `ts` n'est pas fait de paquets de 188 octets synchronisés, ou si aucune PMT ne précède `packet`.
#[must_use]
pub fn first_pmt_after(ts: &[u8], packet: u64) -> Vec<u8> {
    let pmts: BTreeSet<u16> = sections(ts, 0, u64::MAX)
        .iter()
        .flat_map(pmt_pids)
        .collect();
    let (mut out, mut table) = (Vec::new(), None);
    for (n, p) in packets(ts) {
        if n < packet && pmts.contains(&pid_of(p)) {
            table = Some(p);
            continue;
        }
        out.extend_from_slice(p);
        if n == packet {
            out.extend_from_slice(table.expect("aucune PMT avant ce paquet"));
        }
    }
    out
}

/// Octets de `body` (début d'un PES) que prend un délimiteur d'access unit ; 0 s'il n'y en a pas.
fn delimiter_len(codec: Codec, body: &[u8]) -> usize {
    let zeros = body.iter().take_while(|&&b| b == 0).count();
    if zeros < 2 || body.get(zeros) != Some(&1) {
        return 0;
    }
    let nal = zeros + 1;
    let len = match (codec, body.get(nal)) {
        (Codec::H264, Some(b)) if b & 0x1F == 9 => 2,
        (Codec::Hevc, Some(b)) if (b >> 1) & 0x3F == 35 => 3,
        _ => return 0,
    };
    (nal + len).min(body.len())
}

/// Paquet d'en-tête `head` (4 octets), au champ d'adaptation `field` (sans sa longueur) allongé de
/// bourrage pour que `data` finisse le paquet.
fn stuffed(head: [u8; 4], field: &[u8], data: &[u8]) -> [u8; PACKET] {
    let mut p = [0xFF; PACKET];
    p[..4].copy_from_slice(&head);
    let room = PACKET - 4 - data.len();
    p[3] = (p[3] & 0xCF) | 0x10;
    if room > 0 {
        p[3] |= 0x20;
        p[4] = u8::try_from(room - 1).expect("moins d'un paquet");
        if room > 1 {
            p[5] = 0;
        }
        p[5..5 + field.len()].copy_from_slice(field);
    }
    p[PACKET - data.len()..].copy_from_slice(data);
    p
}

/// Sépare chaque début de PES de `pid` de ce qui le suit : le paquet qui l'ouvre ne porte plus que
/// l'en-tête PES, et le délimiteur d'access unit s'il y en a un ; le reste de sa charge part dans un
/// paquet ajouté juste après. Le champ d'adaptation (PCR compris) reste sur le premier. Les compteurs
/// du PID suivent, une perte déjà présente restant visible ; les octets d'ES et les horodatages sont
/// les mêmes. Un en-tête PES à cheval sur deux paquets est laissé tel quel.
///
/// # Panics
/// Si `ts` n'est pas fait de paquets de 188 octets synchronisés, si aucune PMT ne déclare `pid`, ou
/// si un de ses PES n'a pas de code de début.
#[must_use]
pub fn split_heads(ts: &[u8], pid: u16) -> Vec<u8> {
    let codec = codec_of(ts, pid);
    let mut out = Vec::with_capacity(ts.len());
    let mut added = 0u8;
    for (_, p) in packets(ts) {
        let mut p = *p;
        if pid_of(&p) != pid {
            out.extend(p);
            continue;
        }
        let renumber = |p: &mut [u8; PACKET], by: u8| {
            p[3] = (p[3] & 0xF0) | (p[3].wrapping_add(by) & 0x0F);
        };
        renumber(&mut p, added);
        let data = payload(&p);
        let head = (starts_unit(&p) && !data.is_empty())
            .then(|| pes_header_len(data))
            .flatten()
            .map(|h| h + delimiter_len(codec, &data[h..]))
            .filter(|&h| h < data.len());
        let Some(head) = head else {
            out.extend(p);
            continue;
        };
        let field = if p[3] & 0x20 != 0 {
            &p[5..5 + usize::from(p[4])]
        } else {
            &[]
        };
        let id = [p[0], p[1], p[2], p[3]];
        out.extend(stuffed(id, field, &data[..head]));
        let mut rest = stuffed([id[0], id[1] & 0xBF, id[2], id[3]], &[], &data[head..]);
        renumber(&mut rest, 1);
        out.extend(rest);
        added = added.wrapping_add(1);
    }
    out
}

/// Unité MPEG-2 : code de début `code`, puis les champs (largeur, valeur), complétés de zéros.
fn mpeg2_unit(code: u8, fields: &[(u32, u64)]) -> Vec<u8> {
    let (bits, value) = fields
        .iter()
        .fold((0, 0u64), |(n, v), &(w, x)| (n + w, v << w | x));
    let len = usize::try_from(bits.div_ceil(8)).expect("petit");
    let value = value << (64 - bits);
    let mut out = vec![0, 0, 1, code];
    out.extend(&value.to_be_bytes()[..len]);
    out
}

/// Flux MPEG-2 entrelacé de `pictures` images codées chacune en deux champs (haut puis bas), un PES
/// et un PTS par champ : 720 × 576 à 25 i/s, une image I toutes les 12, des P sinon. La vidéo est sur
/// [`VIDEO_PID`](crate::tstd_mux::VIDEO_PID). Les tranches sont factices : le flux s'indexe, il ne se
/// décode pas.
#[must_use]
pub fn paired_fields(pictures: u32) -> Vec<u8> {
    coded_pictures((0..pictures).map(|_| (true, 3600)))
}

/// Comme [`paired_fields`], chaque image étant donnée par « codée en deux champs » (sinon une trame) et
/// sa durée en ticks de 90 kHz.
#[must_use]
pub fn coded_pictures(pictures: impl IntoIterator<Item = (bool, i64)>) -> Vec<u8> {
    const GOP: u64 = 12;
    // Structure (`picture_structure`) : 1 champ haut, 2 champ bas, 3 trame.
    let coded = |picture: u64, structure: u64, pts: i64| {
        let rank = picture % GOP;
        let intra = rank == 0 && structure != 2;
        let mut au = Vec::new();
        if intra {
            // Séquence 4:3 à 25 i/s, Main@Main entrelacé, GOP fermé.
            au.extend(mpeg2_unit(0xB3, &[(32, 0x2D02_4023), (32, 0xFFFF_E018)]));
            au.extend(mpeg2_unit(0xB5, &[(32, 0x1482_0001), (16, 0)]));
            au.extend(mpeg2_unit(
                0xB8,
                &[(12, 0), (1, 1), (12, 0), (1, 1), (1, 0)],
            ));
        }
        let (kind, forward) = if intra { (1, 0xFF) } else { (2, 0x11) };
        let mut header = vec![(10, rank), (3, kind), (16, 0xFFFF)];
        if !intra {
            header.push((4, 7));
        }
        header.push((1, 0));
        au.extend(mpeg2_unit(0x00, &header));
        let extension = [
            (4, 8),
            (8, forward),
            (8, 0xFF),
            (2, 0),
            (2, structure),
            (10, 0),
        ];
        au.extend(mpeg2_unit(0xB5, &extension));
        au.extend(mpeg2_unit(0x01, &[(24, 0x002B_7E7F)]));
        au.extend([0x55; 600]);
        TestAu {
            bytes: au,
            pts,
            dts: None,
            stamps: StampFlags::PTS.with(StampFlags::OWN_PES),
        }
    };
    let (mut aus, mut pts) = (Vec::new(), 90_000);
    for (n, (fields, duration)) in (0..).zip(pictures) {
        if fields {
            aus.push(coded(n, 1, pts));
            aus.push(coded(n, 2, pts + duration / 2));
        } else {
            aus.push(coded(n, 3, pts));
        }
        pts += duration;
    }
    TstdMux::constant(2_000_000)
        .video(Codec::Mpeg2, aus)
        .build()
        .0
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use super::*;
    use crate::tstd_mux::VIDEO_PID;
    use crate::{corpus_file, ffmpeg_es, ffprobe_frames, ffprobe_packets, tsduck_continuity};

    /// Vidéos servant de base aux amputations ; toutes sur [`VIDEO_PID`].
    const BASES: [&str; 12] = [
        "h264_720p_nob",
        "h264_720p_closed",
        "h264_720p_recovery",
        "h264_720p_pes_grouped",
        "h264_720p_pes_split",
        "h264_720p_pts_wrap",
        "hevc_720p_main10",
        "hevc_720p_open_gop",
        "mpeg2_576i_closed",
        "mpeg2_576i_open",
        "mpeg2_pulldown",
        "ts_no_aud",
    ];

    fn load(name: &str) -> Vec<u8> {
        std::fs::read(corpus_file(name)).unwrap()
    }

    fn packet(ts: &[u8], n: u64) -> &[u8] {
        &ts[usize::try_from(n).unwrap() * PACKET..][..PACKET]
    }

    /// Égalité de flux entiers : `assert_eq` écrirait des mégaoctets en cas d'échec.
    fn same(a: &[u8], b: &[u8]) -> bool {
        a == b
    }

    /// `ts` dans un fichier temporaire, le temps de `f`.
    fn on_disk<T>(ts: &[u8], f: impl FnOnce(&Path) -> T) -> T {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("coupe.ts");
        std::fs::write(&path, ts).unwrap();
        f(&path)
    }

    /// Compteurs continus sur chaque PID (paquets nuls exceptés).
    fn continuous(ts: &[u8]) -> bool {
        let mut last: BTreeMap<u16, u8> = BTreeMap::new();
        ts.chunks(PACKET).all(|p| {
            let step = u8::from(p[3] & 0x10 != 0);
            let cc = p[3] & 0x0F;
            pid_of(p) == 0x1FFF
                || last
                    .insert(pid_of(p), cc)
                    .is_none_or(|l| (l + step) & 0x0F == cc)
        })
    }

    #[test]
    fn map_matches_ffprobe() {
        for name in BASES {
            let ts = load(name);
            let path = corpus_file(name);
            let map = picture_map(&ts, VIDEO_PID);
            let probed = ffprobe_packets(&path);
            assert_eq!(map.len(), probed.len(), "{name} : nombre d'images");
            // `ffprobe` soustrait 2^33 à tout le flux quand il repasse par zéro.
            let shift = map[0].pts - probed[0].pts.unwrap();
            assert!([0, WRAP].contains(&shift), "{name} : décalage {shift}");
            assert_eq!(shift != 0, name == "h264_720p_pts_wrap");
            let grouped = name == "h264_720p_pes_grouped";
            for (i, (m, p)) in map.iter().zip(&probed).enumerate() {
                assert_eq!(usize::try_from(m.decode).unwrap(), i);
                // Sans horodatage dans le PES, `ffprobe` n'en rend pas (`pes_grouped` seul).
                assert_eq!(p.pts.is_none(), grouped && i % 2 == 1, "{name}, image {i}");
                if let (Some(pts), Some(dts)) = (p.pts, p.dts) {
                    assert_eq!((m.pts, m.dts), (pts + shift, dts + shift), "{name}, {i}");
                }
                // Place du PES de l'image : son 1er paquet, si elle en ouvre un.
                if !grouped && name != "h264_720p_pes_split" {
                    assert_eq!(Some(m.packets[0] * 188), p.pos, "{name}, image {i}");
                }
            }
            let mut shown: Vec<&SourcePicture> = map.iter().collect();
            shown.sort_by_key(|m| m.pres);
            assert!(shown.is_sorted_by(|a, b| a.pts < b.pts), "{name}");
            // Les PTS manquants de `pes_grouped` empêchent la lecture par image : ses images sont
            // celles de sa source.
            if grouped {
                let source = picture_map(&load("h264_720p_nob"), VIDEO_PID);
                let facts = |m: &SourcePicture| (m.pts, m.dts, m.kind, m.reference, m.pres);
                assert!(map.iter().map(facts).eq(source.iter().map(facts)));
                continue;
            }
            let ours: Vec<(i64, char)> = shown.iter().map(|m| (m.pts - shift, m.kind)).collect();
            let theirs: Vec<(i64, char)> = ffprobe_frames(&path)
                .iter()
                .map(|f| (f.pts, f.pict_type))
                .collect();
            assert_eq!(ours, theirs, "{name} : types");
        }
    }

    /// Chaque paquet du PID appartient à une image, et le début de tranche annoncé en est un.
    #[test]
    fn map_covers_every_packet() {
        for name in BASES {
            let ts = load(name);
            let map = picture_map(&ts, VIDEO_PID);
            let all: BTreeSet<u64> = map.iter().flat_map(|m| m.packets.clone()).collect();
            let sent: BTreeSet<u64> = (0u64..)
                .zip(ts.chunks(PACKET))
                .filter(|(_, p)| pid_of(p) == VIDEO_PID && p[3] & 0x10 != 0)
                .map(|(n, _)| n)
                .collect();
            assert_eq!(all, sent, "{name}");
            for m in &map {
                assert!(m.packets.contains(&m.first_slice), "{name} : {m:?}");
                assert!(m.packets.is_sorted_by(|a, b| a < b), "{name} : {m:?}");
            }
        }
    }

    #[test]
    fn paired_fields_are_one_picture() {
        let ts = paired_fields(30);
        assert!(continuous(&ts));
        let map = picture_map(&ts, VIDEO_PID);
        assert_eq!(map.len(), 30);
        for (i, m) in map.iter().enumerate() {
            let starts = m
                .packets
                .iter()
                .filter(|&&n| starts_unit(packet(&ts, n)))
                .count();
            assert_eq!(starts, 2, "image {i} : un PES par champ");
            assert_eq!(m.pts, map[0].pts + 3600 * i64::try_from(i).unwrap());
            assert_eq!((m.dts, m.reference), (m.pts, true));
            assert_eq!(m.kind, if i % 12 == 0 { 'I' } else { 'P' });
        }
    }

    #[test]
    fn drop_keeps_every_other_byte() {
        let ts = load("h264_720p_nob");
        let map = picture_map(&ts, VIDEO_PID);
        // Ordre et répétitions sans effet.
        let out = drop_packets(&ts, &[7, 3, 7, 1000]);
        let kept: Vec<u8> = ts
            .chunks(PACKET)
            .enumerate()
            .filter(|(n, _)| ![3, 7, 1000].contains(n))
            .flat_map(|(_, p)| p.to_vec())
            .collect();
        assert!(same(&out, &kept));
        assert!(same(&drop_packets(&ts, &[]), &ts));
        // Une image retirée en entier manque à `ffprobe`, et elle seule.
        let gone = &map[30];
        let left = on_disk(&drop_packets(&ts, &gone.packets), ffprobe_packets);
        let want: Vec<i64> = map
            .iter()
            .filter(|m| m.decode != gone.decode)
            .map(|m| m.pts)
            .collect();
        let got: Vec<i64> = left.iter().filter_map(|p| p.pts).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn cut_keeps_tables_first() {
        for name in ["h264_720p_closed", "hevc_720p_main10", "mpeg2_576i_closed"] {
            let ts = load(name);
            let map = picture_map(&ts, VIDEO_PID);
            // Début d'une image I (les jeux HEVC y sont répétés), milieu d'une image.
            let access = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
            for at in [
                map[access].packets[0],
                map[60].packets[map[60].packets.len() / 2],
            ] {
                let raw = cut_before_raw(&ts, at);
                assert!(same(&raw, &ts[usize::try_from(at).unwrap() * PACKET..]));
                let out = cut_before(&ts, at);
                assert!(out.ends_with(&raw), "{name} : la suite est intacte");
                let head = &out[..out.len() - raw.len()];
                let pids: Vec<u16> = head.chunks(PACKET).map(pid_of).collect();
                assert_eq!(pids, [0, 0x1000], "{name}");
                assert!(head.chunks(PACKET).all(starts_unit));
                assert!(continuous(&out), "{name} : compteurs");
                assert_eq!(on_disk(&out, tsduck_continuity), [], "{name}");
            }
            // Images d'après une coupe sur un début d'image : les mêmes.
            let cut = picture_map(&cut_before(&ts, map[access].packets[0]), VIDEO_PID);
            let facts = |m: &SourcePicture| (m.pts, m.dts, m.kind);
            assert!(cut.iter().map(facts).eq(map[access..].iter().map(facts)));
            assert!(cut_before(&ts, 0) == ts, "rien avant : rien à remettre");
        }
    }

    #[test]
    fn scramble_changes_two_bits_only() {
        let ts = load("h264_720p_nob");
        let mut out = ts.clone();
        let list = [5, 9, 200];
        scramble(&mut out, &list);
        for (n, (a, b)) in (0u64..).zip(ts.chunks(PACKET).zip(out.chunks(PACKET))) {
            let mut want = a.to_vec();
            if list.contains(&n) {
                assert_eq!(a[3] >> 6, 0);
                want[3] |= 0x80;
            }
            assert_eq!(b, want, "paquet {n}");
        }
    }

    #[test]
    fn pmt_after_removes_the_first_tables_only() {
        let ts = load("h264_720p_closed");
        let at = picture_map(&ts, VIDEO_PID)[40].packets[0];
        let out = pmt_after(&ts, at);
        let pmt = |n: u64, p: &[u8]| pid_of(p) == 0x1000 && n < at;
        let want: Vec<u8> = (0u64..)
            .zip(ts.chunks(PACKET))
            .filter(|(n, p)| !pmt(*n, p))
            .flat_map(|(_, p)| p.to_vec())
            .collect();
        assert!(want.len() < ts.len());
        assert!(same(&out, &want));
    }

    #[test]
    fn split_heads_keeps_the_stream() {
        for name in BASES {
            let ts = load(name);
            let out = split_heads(&ts, VIDEO_PID);
            let path = corpus_file(name);
            assert!(continuous(&out), "{name} : compteurs");
            let (es, packets) = on_disk(&out, |p| (ffmpeg_es(p), ffprobe_packets(p)));
            assert!(es == ffmpeg_es(&path), "{name} : octets d'ES");
            // Tout sauf la place dans le fichier.
            let bare = |v: Vec<crate::ProbePacket>| -> Vec<crate::ProbePacket> {
                v.into_iter()
                    .map(|p| crate::ProbePacket { pos: None, ..p })
                    .collect()
            };
            assert_eq!(bare(packets), bare(ffprobe_packets(&path)), "{name}");
            // Autres PID et PCR : intacts, dans l'ordre.
            let others = |ts: &[u8]| -> Vec<Vec<u8>> {
                ts.chunks(PACKET)
                    .filter_map(|p| {
                        if pid_of(p) != VIDEO_PID {
                            return Some(p.to_vec());
                        }
                        let pcr = p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x10 != 0;
                        pcr.then(|| p[5..12].to_vec())
                    })
                    .collect()
            };
            assert!(others(&out) == others(&ts), "{name} : autres paquets");
            let (map, before) = (picture_map(&out, VIDEO_PID), picture_map(&ts, VIDEO_PID));
            let facts = |m: &SourcePicture| (m.pts, m.dts, m.kind, m.reference, m.pres);
            assert!(map.iter().map(facts).eq(before.iter().map(facts)), "{name}");
            for m in &map {
                assert!(!starts_unit(packet(&out, m.first_slice)), "{name} : {m:?}");
            }
            // Déjà séparé : plus rien à faire.
            assert!(split_heads(&out, VIDEO_PID) == out, "{name}");
        }
    }
}
