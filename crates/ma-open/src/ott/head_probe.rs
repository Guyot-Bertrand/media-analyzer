//! Lecture légère de la tête d'un segment TS (contrôle des manifestes, spec §3.3) : premier PTS
//! de la vidéo, point d'accès aléatoire en tête, codec, profil et niveau, taille d'image et durée
//! d'une image, sans indexer le segment.
//!
//! - **Vidéo** : 1re vidéo analysée (H.264, HEVC, MPEG-2) du 1er programme de la PAT. PAT et PMT
//!   lues chacune dans un seul paquet (cas des segments HLS) ; partout dans la tête, avant ou
//!   après le 1er PES vidéo.
//! - **1er PES vidéo daté** : son PTS, sa 1re unité (point d'accès selon le découpeur de `ma-es`,
//!   comme l'index), le SPS de cette unité (profil et niveau bruts, taille d'image rognée par
//!   `ma_es::au_data`). La durée d'une image est l'écart de DTS (à défaut de PTS) avec le PES
//!   vidéo suivant.
//! - **Bornes** : l'entrée est bornée par l'appelant ([`HEAD_PROBE_BYTES`]) ; aucune allocation
//!   au-delà de sa taille. Entrée hostile : champs absents, jamais de panique.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_bmff::{
    CodecConfig, FragmentReader, Limits, Movie, parse_movie, read_header, read_tree, to_90k,
};
use ma_core::Codec;
use ma_es::RapClass;
use ma_ts::{
    PacketFormat, Section, StreamKind, TS_PACKET_SIZE, detect_format, parse_packet, parse_pat,
    parse_pes_header, parse_pmt, stream_kind,
};

/// Octets lus au plus en tête d'un segment ; on commence par [`HEAD_PROBE_FIRST`], puis on
/// double tant que [`probe_head`] rend [`NeedMore`].
pub const HEAD_PROBE_BYTES: u64 = 512 * 1024;
/// Première lecture de la tête d'un segment.
pub const HEAD_PROBE_FIRST: u64 = 64 * 1024;

/// Modulo des horodatages MPEG (33 bits).
const WRAP: i64 = 1 << 33;

/// Ce que la tête d'un segment révèle (`None` : inconnu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeadProbe {
    /// PTS du 1er PES vidéo daté (ticks à 90 kHz).
    pub first_pts: Option<i64>,
    /// La 1re unité vidéo est un point d'accès aléatoire.
    pub first_is_rap: Option<bool>,
    pub codec: Option<Codec>,
    /// `profile_idc` et `level_idc` du SPS (H.264, HEVC).
    pub profile_level: Option<(u8, u8)>,
    /// Taille d'image affichée (rognage appliqué).
    pub resolution: Option<(u32, u32)>,
    /// Durée d'une image (ticks à 90 kHz).
    pub frame_duration: Option<i64>,
}

/// Le 1er PES vidéo daté (et le début du suivant) n'est pas dans les octets donnés.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeedMore;

/// Lit la tête `bytes` d'un segment TS (voir le module).
///
/// # Errors
/// [`NeedMore`] si le 1er PES vidéo daté n'est pas entier dans `bytes` (le début du PES vidéo
/// suivant le borne) ; l'appelant élargit ([`HEAD_PROBE_FIRST`], puis par doublement) jusqu'à
/// [`HEAD_PROBE_BYTES`], puis prend ce qu'il a (lecture finale, champs inconnus à `None`).
pub fn probe_head(bytes: &[u8]) -> Result<HeadProbe, NeedMore> {
    probe(bytes, false)
}

/// [`probe_head`] sur la tête entière (segment plus court, ou borne atteinte) : ce qui est
/// connu.
pub(crate) fn probe_head_final(bytes: &[u8]) -> HeadProbe {
    probe(bytes, true).unwrap_or_default()
}

/// Paquets de 188 octets de `bytes`, au format détecté.
fn packets(bytes: &[u8], fmt: PacketFormat, start: usize) -> impl Iterator<Item = &[u8; 188]> {
    let step = fmt.size();
    (0..)
        .map(move |k| start + k * step)
        .take_while(move |&at| at + TS_PACKET_SIZE <= bytes.len())
        .filter_map(move |at| bytes[at..at + TS_PACKET_SIZE].try_into().ok())
}

/// Section PSI tenue dans la charge d'un paquet qui en porte le début.
fn one_packet_section(payload: &[u8]) -> Option<Section> {
    let pointer = usize::from(*payload.first()?);
    let s = payload.get(1 + pointer..)?;
    let head: [u8; 3] = s.get(..3)?.try_into().ok()?;
    let len = usize::from(u16::from(head[1] & 0x0F) << 8 | u16::from(head[2]));
    let total = 3 + len;
    if len < 9 || total > s.len() {
        return None;
    }
    Some(Section {
        table_id: head[0],
        table_id_ext: u16::from(s[3]) << 8 | u16::from(s[4]),
        version: (s[5] >> 1) & 0x1F,
        current: s[5] & 1 != 0,
        section_number: s[6],
        last_section_number: s[7],
        body: s[8..total - 4].to_vec(),
        crc_ok: true,
        offset: 0,
        packet: 0,
        head,
        len: total,
    })
}

/// PID et codec de la 1re vidéo analysée du 1er programme.
fn find_video(bytes: &[u8], fmt: PacketFormat, start: usize) -> Option<(u16, Codec)> {
    let mut pmt_pid: Option<u16> = None;
    let mut seen_pat = false;
    // Deux passes au plus : la PMT peut précéder la PAT dans la tête.
    for _ in 0..2 {
        for p in packets(bytes, fmt, start) {
            let Ok(pkt) = parse_packet(p) else { continue };
            if !pkt.header.pusi {
                continue;
            }
            if pkt.header.pid == 0 && pmt_pid.is_none() {
                seen_pat = true;
                pmt_pid = one_packet_section(pkt.payload)
                    .and_then(|s| parse_pat(&s))
                    .and_then(|pat| pat.programs.first().map(|&(_, pid)| pid));
            } else if Some(pkt.header.pid) == pmt_pid {
                // PMT sur plusieurs paquets (rare en HLS) : non lue, on cherche la suivante.
                let Some(pmt) = one_packet_section(pkt.payload).and_then(|s| parse_pmt(&s)) else {
                    continue;
                };
                return pmt.streams.iter().find_map(|s| {
                    match stream_kind(s.stream_type, &s.descriptors) {
                        StreamKind::Video(Some(c)) => Some((s.pid, c)),
                        _ => None,
                    }
                });
            }
        }
        if !seen_pat {
            return None;
        }
    }
    None
}

/// Premier PES vidéo daté : PTS, DTS (à défaut le PTS), octets d'ES, et DTS (ou PTS) du PES
/// vidéo suivant s'il commence dans la tête.
struct FirstPes {
    pts: i64,
    dts: i64,
    es: Vec<u8>,
    next_dts: Option<i64>,
    /// Le PES suivant commence dans la tête : le 1er est entier.
    complete: bool,
}

fn first_pes(bytes: &[u8], fmt: PacketFormat, start: usize, pid: u16) -> Option<FirstPes> {
    let mut cur: Option<FirstPes> = None;
    for p in packets(bytes, fmt, start) {
        let Ok(pkt) = parse_packet(p) else { continue };
        if pkt.header.pid != pid || pkt.header.afc & 1 == 0 {
            continue;
        }
        if pkt.header.pusi {
            let Ok(h) = parse_pes_header(pkt.payload) else {
                continue;
            };
            if let Some(f) = cur.as_mut() {
                f.next_dts = h.dts.or(h.pts).and_then(|t| i64::try_from(t).ok());
                f.complete = true;
                break;
            }
            let Some(pts) = h.pts.and_then(|t| i64::try_from(t).ok()) else {
                continue;
            };
            let dts = h.dts.and_then(|t| i64::try_from(t).ok()).unwrap_or(pts);
            cur = Some(FirstPes {
                pts,
                dts,
                es: pkt.payload.get(h.header_len..).unwrap_or_default().to_vec(),
                next_dts: None,
                complete: false,
            });
        } else if let Some(f) = cur.as_mut() {
            f.es.extend_from_slice(pkt.payload);
        }
    }
    cur
}

/// Unités (NAL, ou codes de début MPEG-2) d'un ES en Annex B : octets après le code de début.
fn units(es: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts: Vec<usize> = es
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(i, _)| i + 3)
        .collect();
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|&s| s - 3)
        .chain(std::iter::once(es.len()))
        .collect();
    starts
        .into_iter()
        .zip(ends)
        .map(move |(a, b)| es.get(a..b.max(a)).unwrap_or_default())
}

/// Premiers `n` octets du RBSP de `nal` (octets d'émulation `00 00 03` retirés).
fn rbsp(nal: &[u8], n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    let mut zeros = 0;
    for &b in nal {
        if out.len() >= n {
            break;
        }
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// `profile_idc` et `level_idc` du 1er SPS de l'ES.
fn profile_level(codec: Codec, es: &[u8]) -> Option<(u8, u8)> {
    units(es).find_map(|u| match codec {
        Codec::H264 if u.first().is_some_and(|b| b & 0x1F == 7) => {
            let r = rbsp(u.get(1..)?, 3);
            Some((*r.first()?, *r.get(2)?))
        }
        Codec::Hevc if u.first().is_some_and(|b| (b >> 1) & 0x3F == 33) => {
            let r = rbsp(u.get(2..)?, 13);
            Some((*r.get(1)? & 0x1F, *r.get(12)?))
        }
        _ => None,
    })
}

/// Écart `a - b` de deux horodatages de 33 bits, ramené dans `[-2^32, 2^32)`.
pub(crate) fn ts_diff(a: i64, b: i64) -> i64 {
    let d = (a - b).rem_euclid(WRAP);
    if d >= WRAP / 2 { d - WRAP } else { d }
}

fn probe(bytes: &[u8], last: bool) -> Result<HeadProbe, NeedMore> {
    let more = |known: HeadProbe| if last { Ok(known) } else { Err(NeedMore) };
    let Some((fmt, sync)) = detect_format(bytes) else {
        // Assez d'octets sans paquet TS : ce n'est pas un TS (fMP4…), rien à lire.
        return if bytes.len() as u64 >= HEAD_PROBE_FIRST {
            Ok(HeadProbe::default())
        } else {
            more(HeadProbe::default())
        };
    };
    let start = sync;
    let Some((pid, codec)) = find_video(bytes, fmt, start) else {
        return more(HeadProbe::default());
    };
    let mut probe = HeadProbe {
        codec: Some(codec),
        ..HeadProbe::default()
    };
    let Some(pes) = first_pes(bytes, fmt, start, pid) else {
        return more(probe);
    };
    if !pes.complete && !last {
        return Err(NeedMore);
    }
    probe.first_pts = Some(pes.pts);
    probe.frame_duration = pes
        .next_dts
        .map(|n| ts_diff(n, pes.dts))
        .filter(|&d| d > 0 && d < 90_000);
    let mut framer = ma_es::framer(codec);
    let mut aus = Vec::new();
    framer.push(&pes.es, &mut aus);
    framer.finish(&mut aus);
    if let Some(first) = aus.first() {
        probe.first_is_rap = Some(first.meta.rap != RapClass::None);
        let au = usize::try_from(first.start)
            .ok()
            .zip(usize::try_from(first.end).ok())
            .and_then(|(a, b)| pes.es.get(a..b.min(pes.es.len())));
        if let Some(au) = au {
            probe.profile_level = profile_level(codec, au);
            probe.resolution = ma_es::au_data(codec, au, &[], &[])
                .seq
                .map(|s| (s.width, s.height));
        }
    }
    Ok(probe)
}

/// Ce que l'alignement d'une variante fMP4 retient de son init (`EXT-X-MAP`) : timescale,
/// `track_ID` et `media_time` (liste d'édition) de sa 1re piste vidéo ; les `trex` du film
/// (valeurs par défaut des fragments) sont gardés à part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitInfo {
    pub timescale: u32,
    pub video_track: u32,
    pub media_time: i64,
    /// Film de l'init (pour les `trex`) ; codec et dimensions de la piste.
    movie: Arc<Movie>,
    codec: Option<Codec>,
    resolution: Option<(u32, u32)>,
}

/// Limites de lecture d'une tête (init ou début de segment), celles par défaut de `ma-bmff`.
fn head_limits() -> Limits {
    Limits::default()
}

/// Init d'une variante fMP4 : sa 1re piste vidéo (timescale non nul). `None` : octets illisibles
/// (arbre ou `moov` en échec), sans `moov` ou sans vidéo.
#[must_use]
pub fn init_info(init_bytes: &[u8]) -> Option<InitInfo> {
    let cancel = AtomicBool::new(false);
    let limits = head_limits();
    let len = init_bytes.len() as u64;
    let tree = read_tree(&init_bytes, 0..len, &limits, &cancel).ok()?;
    let movie = parse_movie(&init_bytes, &tree, &limits, &cancel).ok()?;
    let track = movie
        .tracks
        .iter()
        .find(|t| &t.handler == b"vide" && t.timescale > 0)?;
    let media_time = track
        .edits
        .iter()
        .find(|e| e.media_time != -1)
        .map_or(0, |e| e.media_time);
    let codec = track.entries.iter().find_map(|e| match e.config {
        CodecConfig::Avc(_) => Some(Codec::H264),
        CodecConfig::Hevc(_) => Some(Codec::Hevc),
        CodecConfig::Mpeg2Video => Some(Codec::Mpeg2),
        _ => None,
    });
    Some(InitInfo {
        timescale: track.timescale,
        video_track: track.track_id,
        media_time,
        codec,
        resolution: (track.width > 0 && track.height > 0).then_some((track.width, track.height)),
        movie: Arc::new(movie),
    })
}

/// fMP4 : 1er instant de présentation du 1er fragment (`tfdt` + plus petit décalage de
/// composition de son 1er `trun`, moins `media_time`, en 90 kHz), point d'accès d'après les
/// drapeaux du 1er échantillon. [`NeedMore`] tant que le 1er `trun` n'est pas lu.
///
/// Le plus petit instant de composition est pris sur les échantillons de la piste vidéo du 1er
/// fragment (tous ses `trun`) : au plus tôt de ce fragment. Codec et dimensions viennent de
/// l'init ; la durée d'image, du 1er échantillon.
///
/// # Errors
/// [`NeedMore`] si le 1er `moof` n'est pas entier dans `bytes`.
pub fn probe_head_fmp4(bytes: &[u8], init: &InitInfo) -> Result<HeadProbe, NeedMore> {
    probe_fmp4(bytes, init, false)
}

/// [`probe_head_fmp4`] sur des octets qui ne grandiront plus : ce qui est connu.
pub(crate) fn probe_head_fmp4_final(bytes: &[u8], init: &InitInfo) -> HeadProbe {
    probe_fmp4(bytes, init, true).unwrap_or_default()
}

fn probe_fmp4(bytes: &[u8], init: &InitInfo, last: bool) -> Result<HeadProbe, NeedMore> {
    let known = HeadProbe {
        codec: init.codec,
        resolution: init.resolution,
        ..HeadProbe::default()
    };
    let more = |known: HeadProbe| if last { Ok(known) } else { Err(NeedMore) };
    let len = bytes.len() as u64;
    // 1er `moof` de premier niveau, entier.
    let mut pos = 0u64;
    let mut moof = None;
    for _ in 0..64 {
        let Ok(Some(h)) = read_header(&bytes, pos, len) else {
            return more(known);
        };
        if h.size_invalid() || h.size < u64::from(h.header_len) {
            return Ok(known);
        }
        if &h.kind == b"moof" {
            if h.end() > len {
                return more(known);
            }
            moof = Some(h.offset);
            break;
        }
        if h.end() >= len {
            return more(known);
        }
        pos = h.end();
    }
    let Some(moof) = moof else {
        return Ok(known);
    };
    let cancel = AtomicBool::new(false);
    let mut reader = FragmentReader::new(Some(&init.movie));
    let Ok(Some(frag)) = reader.next(&bytes, moof, len, &head_limits(), &cancel) else {
        return Ok(known);
    };
    let Some(traf) = frag
        .trafs
        .iter()
        .find(|t| t.track_id == init.video_track && !t.samples.is_empty())
    else {
        return Ok(known);
    };
    let Some(earliest) = traf
        .samples
        .iter()
        .map(|s| i128::from(s.dts) + i128::from(s.cts_offset))
        .min()
    else {
        return Ok(known);
    };
    let first = &traf.samples[0];
    let ts = u64::from(init.timescale);
    Ok(HeadProbe {
        first_pts: Some(to_90k(earliest - i128::from(init.media_time), ts)),
        first_is_rap: Some(first.sync),
        frame_duration: Some(to_90k(i128::from(first.duration), ts))
            .filter(|&d| d > 0 && d < 90_000),
        ..known
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rbsp_drops_emulation_bytes() {
        assert_eq!(rbsp(&[1, 0, 0, 3, 0, 2, 9], 5), vec![1, 0, 0, 0, 2]);
        assert_eq!(rbsp(&[0, 0, 3], 8), vec![0, 0]);
    }

    #[test]
    fn timestamp_difference_wraps() {
        assert_eq!(ts_diff(10, WRAP - 10), 20);
        assert_eq!(ts_diff(WRAP - 10, 10), -20);
        assert_eq!(ts_diff(3600, 0), 3600);
    }

    #[test]
    fn h264_profile_and_level_from_sps() {
        let es = [
            0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1F, 0xAC, 0, 0, 1, 0x68, 0xEE,
        ];
        assert_eq!(profile_level(Codec::H264, &es), Some((100, 31)));
        assert_eq!(profile_level(Codec::Mpeg2, &es), None);
    }

    #[test]
    fn short_or_foreign_heads() {
        assert_eq!(probe(&[], false), Err(NeedMore));
        assert_eq!(probe(&[], true), Ok(HeadProbe::default()));
        let not_ts = vec![0u8; usize::try_from(HEAD_PROBE_FIRST).unwrap()];
        assert_eq!(probe(&not_ts, false), Ok(HeadProbe::default()));
        assert_eq!(probe_head_final(&[0x47; 188 * 6]), HeadProbe::default());
    }

    #[test]
    fn hostile_section_lengths() {
        assert!(one_packet_section(&[]).is_none());
        assert!(one_packet_section(&[200]).is_none());
        assert!(one_packet_section(&[0, 0, 0xBF, 0xFF, 1, 2]).is_none());
    }
}
