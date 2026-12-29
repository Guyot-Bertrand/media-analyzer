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
    CodecConfig, FragmentReader, Limits, Movie, Sample, SampleEntry, Track, parse_movie,
    read_header, read_tree, to_90k,
};
use ma_core::Codec;
use ma_es::{AuMeta, Field, NalLeading, RapClass};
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
    /// Taille d'image affichée (rognage appliqué) ; fMP4 : celle de la piste (`tkhd`).
    pub resolution: Option<(u32, u32)>,
    /// fMP4 : taille d'image rognée du SPS de l'init, sans le rapport d'aspect des pixels.
    pub coded: Option<(u32, u32)>,
    /// Durée d'une image (ticks à 90 kHz).
    pub frame_duration: Option<i64>,
    /// Rapport d'aspect des pixels : VUI (TS) ; `pasp`, sinon VUI de l'init (fMP4).
    pub sar: Option<(u32, u32)>,
    /// Type de point d'accès (ISO/IEC 14496-12, annexe I) de la 1re unité vidéo, lu dans ses
    /// octets en clair : 1 (IDR sans images de tête), 2 (IDR avec), 3 (CRA, BLA ou point de
    /// reprise ; 1 s'il est établi qu'aucune image de tête ne le suit), 0 si elle n'en est pas un.
    /// `None` : inconnu (chiffrée, hors de la tête, images de tête non établies).
    pub first_sap: Option<u8>,
    /// `first_sap` inconnu parce que la 1re tranche, en clair, est hors des octets donnés.
    pub first_sap_unread: bool,
    /// Durée exacte d'une image et son échelle, si elle est constante dans la tête.
    pub frame_exact: Option<(u32, u32)>,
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
    next_pts: Option<i64>,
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
                f.next_pts = h.pts.and_then(|t| i64::try_from(t).ok());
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
                next_pts: None,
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

/// Type de point d'accès ([`HeadProbe::first_sap`]) d'une unité `first` ; `leading` : des images qui
/// la suivent au décodage la précèdent à la présentation (`None` : non établi).
fn sap_type(codec: Codec, first: &AuMeta, leading: Option<bool>) -> Option<u8> {
    // Un point de reprise approché n'est pas un départ.
    let class = match first.rap {
        rap if rap.is_start() => rap,
        _ => RapClass::None,
    };
    // Images de tête décodables (RADL, GOP fermé) si elles sont permises, ou aucune (`_N_LP`).
    let (decodable, never) = match class {
        RapClass::None => return Some(0),
        RapClass::Recovery { .. } | RapClass::PocRecovery { .. } => return Some(3),
        RapClass::Idr if codec == Codec::H264 => return Some(1),
        RapClass::Idr => (true, first.first_vcl_type == 20),
        RapClass::Bla => (first.first_vcl_type == 17, first.first_vcl_type == 18),
        RapClass::Cra => (false, false),
        RapClass::Intra { closed_gop, .. } => (closed_gop, false),
    };
    match (leading, decodable) {
        _ if never => Some(1),
        (Some(false), _) => Some(1),
        (Some(true), true) => Some(2),
        (_, false) => Some(3),
        (None, true) => None,
    }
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
        probe.first_is_rap = Some(first.meta.rap.is_start());
        // Unité suivante : dans le même PES, sinon au début du suivant.
        let leading = match aus.get(1) {
            Some(next) if codec == Codec::Hevc => Some(matches!(
                next.meta.leading,
                Some(NalLeading::Skippable | NalLeading::Decodable)
            )),
            Some(_) => None,
            None => pes.next_pts.map(|n| ts_diff(n, pes.pts) < 0),
        };
        if ma_es::first_slice_payload_offset(codec, &pes.es).is_some() {
            probe.first_sap = sap_type(codec, &first.meta, leading);
        } else {
            probe.first_sap_unread = !pes.complete;
        }
        // Un PES de plusieurs unités, ou d'un champ seul, ne donne pas la durée d'une image.
        // MPEG-2 : une image y dure 2 ou 3 champs (`repeat_first_field`).
        if aus.len() == 1 && first.meta.field == Field::Frame && codec != Codec::Mpeg2 {
            probe.frame_exact = probe
                .frame_duration
                .and_then(|d| Some((u32::try_from(d).ok()?, 90_000)));
        }
        let au = usize::try_from(first.start)
            .ok()
            .zip(usize::try_from(first.end).ok())
            .and_then(|(a, b)| pes.es.get(a..b.min(pes.es.len())));
        if let Some(au) = au {
            probe.profile_level = profile_level(codec, au);
            let seq = ma_es::au_data(codec, au, &[], &[]).seq;
            probe.resolution = seq.as_ref().map(|s| (s.width, s.height));
            probe.sar = seq
                .and_then(|s| s.sar)
                .map(|r| (r.num, r.den))
                .filter(|&(n, d)| n > 0 && d > 0);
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
    profile_level: Option<(u8, u8)>,
    resolution: Option<(u32, u32)>,
    coded: Option<(u32, u32)>,
    sar: Option<(u32, u32)>,
}

/// Limites de lecture d'une tête (init ou début de segment), celles par défaut de `ma-bmff`.
fn head_limits() -> Limits {
    Limits::default()
}

/// Init d'une variante fMP4 : sa 1re piste vidéo (timescale non nul). `None` : octets illisibles
/// (arbre ou `moov` en échec), sans `moov` ou sans vidéo.
#[must_use]
pub fn init_info(init_bytes: &[u8]) -> Option<InitInfo> {
    InitInfo::of(Arc::new(read_movie(init_bytes)?))
}

/// Film de `init_bytes` ; `None` : octets illisibles ou sans `moov`.
pub(crate) fn read_movie(init_bytes: &[u8]) -> Option<Movie> {
    let cancel = AtomicBool::new(false);
    let limits = head_limits();
    let len = init_bytes.len() as u64;
    let tree = read_tree(&init_bytes, 0..len, &limits, &cancel).ok()?;
    let movie = parse_movie(&init_bytes, &tree, &limits, &cancel).ok()?;
    Some(movie)
}

impl InitInfo {
    /// Ce que dit `movie` de sa 1re piste vidéo (timescale non nul) ; `None` sans vidéo.
    pub(crate) fn of(movie: Arc<Movie>) -> Option<InitInfo> {
        let track = movie
            .tracks
            .iter()
            .find(|t| &t.handler == b"vide" && t.timescale > 0)?;
        let media_time = track
            .edits
            .iter()
            .find(|e| e.media_time != -1)
            .map_or(0, |e| e.media_time);
        let codec = track.entries.iter().find_map(|e| codec_of(e).map(|c| c.0));
        let mut info = InitInfo {
            timescale: track.timescale,
            video_track: track.track_id,
            media_time,
            codec,
            resolution: (track.width > 0 && track.height > 0)
                .then_some((track.width, track.height)),
            profile_level: None,
            coded: None,
            sar: None,
            movie,
        };
        if let Some(d) = info.declared() {
            (info.profile_level, info.coded, info.sar) = (d.profile_level, d.resolution, d.sar);
        }
        Some(info)
    }

    /// Film de l'init (toutes ses pistes).
    pub(crate) fn movie(&self) -> &Movie {
        &self.movie
    }

    fn track(&self) -> Option<&Track> {
        self.movie
            .tracks
            .iter()
            .find(|t| &t.handler == b"vide" && t.track_id == self.video_track)
    }

    /// `default_KID` du `tenc` de la piste vidéo (sa 1re entrée qui en a un).
    #[must_use]
    pub fn default_kid(&self) -> Option<[u8; 16]> {
        self.track()?
            .entries
            .iter()
            .find_map(|e| e.protection.as_ref()?.default_kid)
    }

    /// Ce que déclarent l'entrée d'échantillon vidéo et le SPS de sa configuration, en clair même
    /// dans une piste chiffrée ; `None` sans entrée d'un codec analysé.
    pub(crate) fn declared(&self) -> Option<InitDecl> {
        let track = self.track()?;
        let (entry, (codec, profile, level, name)) = track
            .entries
            .iter()
            .find_map(|e| codec_of(e).map(|c| (e, c)))?;
        let sps: Vec<&[u8]> = match &entry.config {
            CodecConfig::Avc(c) => c.sps.iter().map(Vec::as_slice).collect(),
            CodecConfig::Hevc(c) => c
                .arrays
                .iter()
                .filter(|(kind, _)| matches!(kind, 32 | 33))
                .flat_map(|(_, nals)| nals.iter().map(Vec::as_slice))
                .collect(),
            _ => Vec::new(),
        };
        let seq = ma_es::stream_decl(codec, &sps, None).map(|d| d.seq);
        let visual = entry.visual.as_ref();
        Some(InitDecl {
            codec,
            profile_level: (codec != Codec::Mpeg2).then_some((profile, level)),
            name,
            resolution: seq
                .as_ref()
                .map(|s| (s.width, s.height))
                .or_else(|| visual.map(|v| (u32::from(v.width), u32::from(v.height))))
                .filter(|&(w, h)| w > 0 && h > 0),
            sar: visual
                .and_then(|v| v.pasp)
                .or_else(|| seq.and_then(|s| s.sar).map(|r| (r.num, r.den)))
                .filter(|&(n, d)| n > 0 && d > 0),
        })
    }
}

/// Valeurs d'un init à comparer à celles d'un manifeste ([`InitInfo::declared`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InitDecl {
    pub(crate) codec: Codec,
    pub(crate) profile_level: Option<(u8, u8)>,
    /// Forme de `@codecs` (RFC 6381).
    pub(crate) name: String,
    /// Taille d'image rognée, sans le rapport d'aspect des pixels.
    pub(crate) resolution: Option<(u32, u32)>,
    pub(crate) sar: Option<(u32, u32)>,
}

/// Codec, profil, niveau et forme `CODECS` (RFC 6381) de la configuration vidéo de l'entrée `e` : son
/// format, puis profil et niveau de la norme, ou Dolby Vision (`dvh1.05.06`) si le format en est un
/// et que l'entrée a sa configuration.
fn codec_of(e: &SampleEntry) -> Option<(Codec, u8, u8, String)> {
    let name = String::from_utf8_lossy(&e.original);
    let dolby = e
        .dovi
        .filter(|_| matches!(&e.original, b"dva1" | b"dvav" | b"dvh1" | b"dvhe"))
        .map(|d| format!("{name}.{:02}.{:02}", d.profile, d.level));
    let (codec, profile, level, form) = match &e.config {
        CodecConfig::Avc(c) => (
            Codec::H264,
            c.profile,
            c.level,
            format!("{name}.{:02x}{:02x}{:02x}", c.profile, c.compat, c.level),
        ),
        CodecConfig::Hevc(c) => {
            let space = ["", "A", "B", "C"][usize::from(c.profile_space & 3)];
            let tier = if c.tier { 'H' } else { 'L' };
            (
                Codec::Hevc,
                c.profile,
                c.level,
                format!(
                    "{name}.{space}{}.{:X}.{tier}{}",
                    c.profile,
                    c.compat.reverse_bits(),
                    c.level
                ),
            )
        }
        CodecConfig::Mpeg2Video => (Codec::Mpeg2, 0, 0, "mp4v.61".to_owned()),
        _ => return None,
    };
    Some((codec, profile, level, dolby.unwrap_or(form)))
}

/// Octets gardés d'une tranche : son en-tête suffit au découpeur.
const SLICE_HEAD: usize = 256;

/// [`HeadProbe::first_sap`] du 1er échantillon de `samples`, d'entrée `entry`, d'après ses unités
/// présentes dans `bytes` ; `None` s'il est chiffré ou illisible, [`NeedMore`] si `bytes` finit avant
/// sa 1re tranche.
fn sample_sap(
    bytes: &[u8],
    codec: Codec,
    entry: Option<&SampleEntry>,
    samples: &[Sample],
) -> Result<Option<u8>, NeedMore> {
    let Some(entry) = entry.filter(|e| e.protection.is_none()) else {
        return Ok(None);
    };
    let prefix = match &entry.config {
        CodecConfig::Avc(c) => usize::from(c.length_size),
        CodecConfig::Hevc(c) => usize::from(c.length_size),
        CodecConfig::Mpeg2Video => 0,
        _ => return Ok(None),
    };
    let Some(first) = samples.first().filter(|s| s.size > 0) else {
        return Ok(None);
    };
    let len = bytes.len() as u64;
    let whole = first.offset.checked_add(u64::from(first.size));
    let cut = whole.is_none_or(|end| end > len);
    let at = |n: u64| usize::try_from(n.min(len)).unwrap_or(bytes.len());
    let data = &bytes[at(first.offset)..at(whole.unwrap_or(len))];
    let meta = first_slice(data, codec, prefix);
    if meta.is_none() && cut {
        return Err(NeedMore);
    }
    let shown = |s: &Sample| i128::from(s.dts) + i128::from(s.cts_offset);
    let leading = (samples.len() > 1).then(|| samples.iter().any(|s| shown(s) < shown(first)));
    Ok(meta.and_then(|m| sap_type(codec, &m, leading)))
}

/// 1re unité d'accès de l'échantillon `data` (longueurs de NAL sur `prefix` octets, 0 : codes de
/// départ), lue jusqu'à sa 1re tranche ; `None` si elle n'y est pas.
fn first_slice(data: &[u8], codec: Codec, prefix: usize) -> Option<AuMeta> {
    let mut es = Vec::new();
    if prefix == 0 {
        ma_es::first_slice_payload_offset(codec, data)?;
        es.extend_from_slice(data);
    } else {
        let mut rest = data;
        loop {
            let (len, tail) = rest.split_at_checked(prefix)?;
            let len = len.iter().fold(0usize, |n, &b| n << 8 | usize::from(b));
            let Some(&head) = tail.first().filter(|_| len > 0) else {
                rest = tail.get(len..)?;
                continue;
            };
            let kind = match codec {
                Codec::Hevc => (head >> 1) & 0x3F,
                _ => head & 0x1F,
            };
            es.extend_from_slice(&[0, 0, 0, 1]);
            if ma_es::is_slice(codec, kind) {
                es.extend_from_slice(&tail[..len.min(tail.len()).min(SLICE_HEAD)]);
                break;
            }
            es.extend_from_slice(tail.get(..len)?);
            rest = &tail[len..];
        }
    }
    let mut framer = ma_es::framer(codec);
    let mut aus = Vec::new();
    framer.push(&es, &mut aus);
    framer.finish(&mut aus);
    aus.first().map(|a| a.meta)
}

/// Durée constante des échantillons (à une unité près, sauf le dernier).
fn constant_duration(samples: &[Sample]) -> Option<u32> {
    let first = samples.first()?.duration;
    let but_last = &samples[..(samples.len() - 1).max(1)];
    (first > 0 && but_last.iter().all(|s| s.duration.abs_diff(first) <= 1)).then_some(first)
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
        profile_level: init.profile_level,
        resolution: init.resolution,
        coded: init.coded,
        sar: init.sar,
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
    let entry = init.track().and_then(|t| {
        t.entries
            .get(usize::try_from(traf.entry).ok()?.checked_sub(1)?)
    });
    let sap = init
        .codec
        .map_or(Ok(None), |c| sample_sap(bytes, c, entry, &traf.samples));
    Ok(HeadProbe {
        first_pts: Some(to_90k(earliest - i128::from(init.media_time), ts)),
        first_is_rap: Some(first.sync),
        frame_duration: Some(to_90k(i128::from(first.duration), ts))
            .filter(|&d| d > 0 && d < 90_000),
        first_sap: sap.unwrap_or(None),
        first_sap_unread: sap.is_err(),
        frame_exact: constant_duration(&traf.samples).map(|d| (d, init.timescale)),
        ..known
    })
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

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

    /// Nom d'une configuration : format de l'entrée, profil et niveau Dolby Vision s'il en est un.
    #[covers("SYN.DOVI.01")]
    #[test]
    fn codec_name_follows_the_entry_format() {
        use ma_core::hdr::DoviConfig;
        let config = ma_bmff::HevcConfig {
            profile: 2,
            level: 153,
            compat: 0x2000_0000,
            ..ma_bmff::HevcConfig::default()
        };
        let mut e = SampleEntry {
            format: *b"encv",
            original: *b"hvc1",
            config: CodecConfig::Hevc(config),
            protection: None,
            offset: 0,
            config_offset: None,
            pcm_frame_bytes: None,
            visual: None,
            dovi: Some(DoviConfig::from_syntax(5 << 9 | 6 << 3 | 0b101, None)),
            mastering: None,
            content_light: None,
            btrt: None,
            esds_rates: None,
            decl: ma_bmff::DeclOffsets::default(),
        };
        let name = |e: &SampleEntry| codec_of(e).unwrap().3;
        assert_eq!(name(&e), "hvc1.2.4.L153");
        e.original = *b"hev1";
        assert_eq!(name(&e), "hev1.2.4.L153");
        e.original = *b"dvh1";
        assert_eq!(name(&e), "dvh1.05.06");
        e.dovi = None;
        assert_eq!(name(&e), "dvh1.2.4.L153");
        assert_eq!(
            codec_of(&e).map(|c| (c.0, c.1, c.2)),
            Some((Codec::Hevc, 2, 153))
        );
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

    #[covers("DASH.CHECK.07")]
    #[test]
    fn access_point_types() {
        let au = |rap, first_vcl_type| AuMeta {
            rap,
            first_vcl_type,
            ..AuMeta::default()
        };
        let sap = |c, rap, t, leading| sap_type(c, &au(rap, t), leading);
        let (h264, hevc) = (Codec::H264, Codec::Hevc);
        assert_eq!(sap(h264, RapClass::None, 1, None), Some(0));
        assert_eq!(sap(h264, RapClass::Idr, 5, None), Some(1));
        // HEVC : IDR_N_LP, IDR_W_RADL selon ses images de tête, CRA.
        let recovery = RapClass::PocRecovery {
            poc_cnt: 0,
            broken_link: false,
            exact: true,
        };
        assert_eq!(sap(hevc, recovery, 1, None), Some(3));
        // Approché : aucun décodage n'en part, ce n'est pas un point d'accès.
        let approx = RapClass::PocRecovery {
            poc_cnt: 0,
            broken_link: false,
            exact: false,
        };
        assert_eq!(sap(hevc, approx, 1, None), Some(0));
        assert_eq!(sap(hevc, RapClass::Idr, 20, None), Some(1));
        assert_eq!(sap(hevc, RapClass::Idr, 19, None), None);
        assert_eq!(sap(hevc, RapClass::Idr, 19, Some(false)), Some(1));
        assert_eq!(sap(hevc, RapClass::Idr, 19, Some(true)), Some(2));
        assert_eq!(sap(hevc, RapClass::Cra, 21, None), Some(3));
        assert_eq!(sap(hevc, RapClass::Cra, 21, Some(true)), Some(3));
        assert_eq!(sap(hevc, RapClass::Cra, 21, Some(false)), Some(1));
    }
}
