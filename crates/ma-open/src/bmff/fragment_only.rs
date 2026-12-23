//! Fragment fMP4 seul (`.m4s` sans son segment d'initialisation ; spec M8 §3.4, MP4.FRAG.01) et
//! désignation de son init.
//!
//! - **Ouvert seul** ([`super::BmffKind::Fragment`]) : la passe d'indexation lit ses fragments
//!   sans film (`FragmentReader::new(None)`, `FragmentChecker::new(None, cmaf)` : contrôles qui ne
//!   demandent pas l'init), publie la liste des fragments et les événements (`emsg`, rangés sans
//!   image), puis [`FragmentOnly`] et le message `mp4-fragment-no-init` (information, `track_ID`
//!   de ses `tfhd`). Aucune image : le fichier s'ouvre quand même
//!   (`MediaFile::opens_without_video`).
//! - **Init désigné** (`Registry::open_with_init`) : compatibilité vérifiée avant toute ouverture
//!   ([`check_init`]) — un `moov` en tête (derrière `ftyp`, `free`, `skip`), chaque `track_ID` des
//!   `tfhd` du fragment déclaré par un `tkhd` du film, codec de chaque vidéo pris en charge — puis
//!   le fragment est rouvert comme une variante d'un seul segment précédée de l'init
//!   (`crate::ott::open_single_fmp4`).
//! - **Init suggéré** ([`suggest_init`]) : dans le dossier d'un fragment local, au plus
//!   [`MAX_LISTED`] entrées lues.
//!
//! Bornes : au plus [`MAX_CHECKED_FRAGMENTS`] fragments lus pour connaître les pistes (en-têtes
//! des `moof` seuls, jamais un `mdat`), au plus [`MAX_LONE_TRACKS`] pistes retenues ; init lu au
//! plus `Limits::max_box_bytes` (son `moov`), et refusé au-delà de
//! [`crate::ott::MAX_SEGMENT_BYTES`] (un init est lu entier par la ressource segmentée).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use ma_bmff::{
    ByteSource, FragmentReader, Limits, Movie, ReadError, parse_movie, read_header, read_tree,
};
use ma_core::Codec;
use ma_io::{HeadError, IoError, Locality, PROBE_BYTES, ReadAt, Source, read_head};

use super::bytes::BmffBytes;
use super::index::TrackConf;
use super::media::video_conf;
use super::reader::{BmffKind, detect_bmff};
use crate::registry::{Location, OpenError, Resolver};

/// Entrées du dossier d'un fragment lues au plus par [`suggest_init`].
pub const MAX_LISTED: usize = 1_000;
/// Fragments lus au plus pour connaître les pistes d'un fragment seul désigné avec un init.
pub const MAX_CHECKED_FRAGMENTS: u32 = 1_000;
/// Pistes (`track_ID` des `tfhd`) retenues au plus pour un fragment seul.
pub const MAX_LONE_TRACKS: usize = 64;
/// Boîtes de premier niveau lues au plus devant le `moov` d'un init (`ftyp`, `free`, `skip`).
const INIT_LEAD_BOXES: u32 = 4;

/// Fragment ouvert seul : pistes de ses `tfhd` (ordre d'apparition, au plus
/// [`MAX_LONE_TRACKS`]) et init suggéré dans son dossier (fragment local seulement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FragmentOnly {
    pub tracks: Vec<u32>,
    pub suggested_init: Option<PathBuf>,
}

/// Raison du refus d'un init désigné (`OpenError::InitIncompatible`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitMismatch {
    /// Pas de `moov` en tête : ce n'est pas un segment d'initialisation.
    NotInit,
    /// Piste `track` du fragment absente du film de l'init.
    UnknownTrack { track: u32 },
    /// Vidéo `track` d'un codec non pris en charge.
    Codec { track: u32 },
    /// Vidéo `track` dont le 1er échantillon synchrone du fragment n'est pas plausible pour le
    /// codec et la taille de préfixe de longueur de l'init (Ruling 33).
    CodecMismatch { track: u32 },
    /// Init trop grand, coupé ou illisible.
    Unreadable,
}

impl InitMismatch {
    /// Valeur du paramètre `reason` de `mp4-init-incompatible`.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            InitMismatch::NotInit => "not-init",
            InitMismatch::UnknownTrack { .. } => "unknown-track",
            InitMismatch::Codec { .. } => "codec",
            InitMismatch::CodecMismatch { .. } => "codec-mismatch",
            InitMismatch::Unreadable => "unreadable",
        }
    }

    /// Paramètre `track` de `mp4-init-incompatible` (piste en cause).
    #[must_use]
    pub fn track(&self) -> Option<u32> {
        match self {
            InitMismatch::UnknownTrack { track }
            | InitMismatch::Codec { track }
            | InitMismatch::CodecMismatch { track } => Some(*track),
            InitMismatch::NotInit | InitMismatch::Unreadable => None,
        }
    }
}

/// Candidats vérifiés au plus par [`suggest_init`] (lecture de leur `moov`).
pub const MAX_SUGGEST_CHECKS: usize = 16;
/// Fragments lus au plus par [`suggest_init`] pour connaître les pistes du fragment.
const SUGGEST_FRAGMENTS: u32 = 16;

/// Longueur du plus long préfixe commun de `a` et `b` (octets, casse ignorée).
fn common_prefix(a: &str, b: &str) -> usize {
    a.bytes()
        .zip(b.bytes())
        .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
        .count()
}

/// Init candidat dans le dossier d'un fragment local (au plus [`MAX_LISTED`] entrées lues ;
/// fichiers seulement, le fragment exclu) : noms `init.mp4`, `init.m4s` et `*init*.mp4|m4s`
/// (casse ignorée). Ordre (Ruling 33) : d'abord un init qui déclare les pistes du fragment
/// (`tkhd` et `trex`, en-têtes et `moov` seuls ; au plus [`MAX_SUGGEST_CHECKS`] candidats
/// vérifiés, pistes lues dans au plus 16 fragments), puis le plus long préfixe de nom commun
/// avec le fragment, puis `init.mp4`, `init.m4s`, les autres, puis l'ordre alphabétique.
/// `None` : dossier illisible ou aucun candidat.
#[must_use]
pub fn suggest_init(fragment: &Path) -> Option<PathBuf> {
    let dir = fragment.parent()?;
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let own = fragment.file_name();
    let own_name = own.and_then(|n| n.to_str()).unwrap_or_default();
    // (préfixe commun, rang du nom, nom, chemin)
    let mut found: Vec<(usize, u8, String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.take(MAX_LISTED) {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        if Some(name.as_os_str()) == own {
            continue;
        }
        let Some(name) = name.to_str() else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let rank = match lower.as_str() {
            "init.mp4" => 0,
            "init.m4s" => 1,
            l if l.contains("init")
                && Path::new(l)
                    .extension()
                    .is_some_and(|e| e == "mp4" || e == "m4s") =>
            {
                2
            }
            _ => continue,
        };
        // Fichier (lien suivi) seulement : un dossier nommé comme un init n'en est pas un.
        if std::fs::metadata(entry.path()).is_ok_and(|m| m.is_file()) {
            found.push((
                common_prefix(name, own_name),
                rank,
                name.to_owned(),
                entry.path(),
            ));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tracks = ma_io::FileSource::open(fragment)
        .ok()
        .and_then(|f| {
            fragment_tracks_in(&Source::File(f), &limits, &cancel, SUGGEST_FRAGMENTS).ok()
        })
        .filter(|t| !t.is_empty());
    if let Some(tracks) = &tracks
        && let Some(k) = found
            .iter()
            .take(MAX_SUGGEST_CHECKS)
            .position(|c| covers(&c.3, tracks, &limits, &cancel))
    {
        return Some(found.swap_remove(k).3);
    }
    found.into_iter().next().map(|c| c.3)
}

/// Erreur de lecture vue par la vérification : annulation ⇒ `Abandoned`, erreur de la source ⇒
/// `Io`, structure illisible ⇒ `Unrecognized`.
fn read_failure(bytes: &BmffBytes<'_>, e: &ReadError) -> OpenError {
    match e {
        ReadError::Cancelled => OpenError::Abandoned,
        ReadError::Io { kind } => OpenError::Io(
            bytes
                .take_error()
                .unwrap_or_else(|| IoError::Os(std::io::Error::from(*kind))),
        ),
        ReadError::Eof | ReadError::Invalid => OpenError::Unrecognized,
    }
}

/// Pistes (`track_ID` des `tfhd`, ordre d'apparition, au plus [`MAX_LONE_TRACKS`]) des
/// fragments de `src` (au plus [`MAX_CHECKED_FRAGMENTS`]) ; `src` doit être un fragment seul
/// (tête), sinon `Unrecognized`.
///
/// # Errors
/// `Unrecognized` (pas un fragment seul, ou aucun `moof`), `Abandoned`, `Io`.
pub(crate) fn fragment_tracks(
    src: &Source,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Vec<u32>, OpenError> {
    fragment_tracks_in(src, limits, cancel, MAX_CHECKED_FRAGMENTS)
}

/// [`fragment_tracks`], au plus `max` fragments lus.
fn fragment_tracks_in(
    src: &Source,
    limits: &Limits,
    cancel: &AtomicBool,
    max: u32,
) -> Result<Vec<u32>, OpenError> {
    let head = read_head(src, PROBE_BYTES)?;
    if detect_bmff(&head) != Some(BmffKind::Fragment) {
        return Err(OpenError::Unrecognized);
    }
    let len = src.len();
    let mut bytes = BmffBytes::new(src, cancel);
    if src.locality() == Locality::Remote {
        bytes = bytes.read_ahead(64 << 10);
    }
    bytes.keep(0, head);
    let mut reader = FragmentReader::new(None);
    let mut tracks: Vec<u32> = Vec::new();
    let mut from = 0u64;
    let mut seen = 0u32;
    while seen < max && from < len {
        let Some(f) = reader
            .next(&bytes, from, len, limits, cancel)
            .map_err(|e| read_failure(&bytes, &e))?
        else {
            break;
        };
        seen += 1;
        for t in &f.trafs {
            if !tracks.contains(&t.track_id) && tracks.len() < MAX_LONE_TRACKS {
                tracks.push(t.track_id);
            }
        }
        from = f.range.end.max(from.saturating_add(1));
    }
    if seen == 0 {
        return Err(OpenError::Unrecognized);
    }
    Ok(tracks)
}

/// Film d'un segment d'initialisation lu sur `src` (Ruling 33) : tête BMFF, `moov` en tête
/// (derrière `ftyp`, `free`, `skip`) avec un `mvex` qui a au moins un `trex`, et aucun `moof` ni
/// `mdat` non vide après lui (autres boîtes tolérées : `ftyp`, `styp`, `free`, `skip`, `sidx`,
/// `uuid`…, en-têtes seuls, au plus `Limits::max_boxes`) ; sinon `NotInit`. Seul le `moov` est
/// lu (au plus `Limits::max_box_bytes`) ; ressource au-delà de
/// [`crate::ott::MAX_SEGMENT_BYTES`], `moov` coupé ou illisible : `Unreadable`.
fn read_init_movie(src: &Source, limits: &Limits, cancel: &AtomicBool) -> Result<Movie, OpenError> {
    let incompatible = |m| Err(OpenError::InitIncompatible(m));
    let len = src.len();
    let head = match read_head(src, PROBE_BYTES) {
        Ok(h) => h,
        Err(HeadError::Empty) => return incompatible(InitMismatch::NotInit),
        Err(e) => return Err(e.into()),
    };
    if detect_bmff(&head).is_none() {
        return incompatible(InitMismatch::NotInit);
    }
    if len > crate::ott::MAX_SEGMENT_BYTES {
        return incompatible(InitMismatch::Unreadable);
    }
    let mut bytes = BmffBytes::new(src, cancel);
    if src.locality() == Locality::Remote {
        bytes = bytes.read_ahead(64 << 10);
    }
    bytes.keep(0, head);
    let header = |at: u64| match read_header(&bytes, at, len) {
        Ok(Some(h)) if !h.size_invalid() && h.size >= u64::from(h.header_len) => Ok(Some(h)),
        Ok(_) | Err(ReadError::Eof | ReadError::Invalid) => Ok(None),
        Err(e) => Err(read_failure(&bytes, &e)),
    };
    // `moov` en tête, derrière `ftyp`, `free`, `skip`.
    let mut at = 0u64;
    let mut moov = None;
    for _ in 0..=INIT_LEAD_BOXES {
        let Some(h) = header(at)? else {
            break;
        };
        match &h.kind {
            b"moov" => {
                moov = Some(h);
                break;
            }
            b"ftyp" | b"free" | b"skip" => at = h.end(),
            _ => break,
        }
    }
    let Some(moov) = moov else {
        return incompatible(InitMismatch::NotInit);
    };
    if moov.size > limits.max_box_bytes || moov.end() > len {
        return incompatible(InitMismatch::Unreadable);
    }
    // Rien d'un fichier complet après le `moov` : ni `moof`, ni `mdat` à échantillons.
    let mut at = moov.end();
    for _ in 0..limits.max_boxes {
        let Some(h) = header(at)? else {
            break;
        };
        let payload = h.size.saturating_sub(u64::from(h.header_len));
        match &h.kind {
            b"moof" => return incompatible(InitMismatch::NotInit),
            b"mdat" if payload > 0 => return incompatible(InitMismatch::NotInit),
            _ => {}
        }
        if h.end() <= at {
            break;
        }
        at = h.end();
    }
    let parsed = (|| {
        bytes.fetch(0, moov.end())?;
        let tree = read_tree(&bytes, 0..moov.end(), limits, cancel)?;
        parse_movie(&bytes, &tree, limits, cancel)
    })();
    let movie = match parsed {
        Ok(m) => m,
        Err(ReadError::Cancelled) => return Err(OpenError::Abandoned),
        Err(_) => return incompatible(InitMismatch::Unreadable),
    };
    if movie.moov.is_none() {
        return incompatible(InitMismatch::Unreadable);
    }
    if movie.extends.as_ref().is_none_or(|e| e.trex.is_empty()) {
        return incompatible(InitMismatch::NotInit);
    }
    Ok(movie)
}

/// Pistes `tracks` du fragment déclarées par l'init `movie` (`tkhd` et `trex`), vidéo d'un codec
/// pris en charge ; rend la configuration des pistes vidéo à contrôler.
fn declared_tracks(movie: &Movie, tracks: &[u32]) -> Result<Vec<TrackConf>, InitMismatch> {
    let trex = |id: u32| {
        movie
            .extends
            .iter()
            .flat_map(|e| &e.trex)
            .any(|t| t.track_id == id)
    };
    let mut videos = Vec::new();
    for &track in tracks {
        let Some(t) = movie.tracks.iter().find(|t| t.track_id == track) else {
            return Err(InitMismatch::UnknownTrack { track });
        };
        if !trex(track) {
            return Err(InitMismatch::UnknownTrack { track });
        }
        if &t.handler == b"vide" {
            videos.push(video_conf(t).map_err(|_| InitMismatch::Codec { track })?);
        }
    }
    Ok(videos)
}

/// En-tête de la 1re unité d'un échantillon de `size` octets (tête `bytes`, préfixe de longueur
/// `length_size`)
/// plausible pour `codec` (Ruling 33) : bit interdit nul, longueur dans l'échantillon ; H.264 :
/// IDR, tranche non IDR, SEI, SPS, PPS ou AUD ; HEVC : `nuh_layer_id` 0, `TemporalId` ≥ 1, IRAP
/// (16 à 23), VPS, SPS, PPS, AUD ou SEI préfixe ; MPEG-2 (sans préfixe) : code de début.
fn plausible(codec: Codec, length_size: u8, bytes: &[u8], size: u32) -> bool {
    let n = usize::from(length_size);
    if n == 0 {
        return codec == Codec::Mpeg2 && bytes.starts_with(&[0, 0, 1]);
    }
    let Some(prefix) = bytes.get(..n) else {
        return false;
    };
    let len = prefix.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b));
    let room = u64::from(size).saturating_sub(n as u64);
    match codec {
        Codec::H264 => {
            let Some(&h) = bytes.get(n) else {
                return false;
            };
            len >= 1 && len <= room && h & 0x80 == 0 && matches!(h & 0x1f, 1 | 5..=9)
        }
        Codec::Hevc => {
            let (Some(&h0), Some(&h1)) = (bytes.get(n), bytes.get(n + 1)) else {
                return false;
            };
            let kind = (h0 >> 1) & 0x3f;
            let layer = ((h0 & 1) << 5) | (h1 >> 3);
            len >= 2
                && len <= room
                && h0 & 0x80 == 0
                && layer == 0
                && h1 & 7 != 0
                && matches!(kind, 16..=23 | 32..=35 | 39)
        }
        Codec::Mpeg2 => false,
    }
}

/// Octets lus au plus en tête d'un échantillon pour le contrôle du codec.
const CODEC_PROBE_BYTES: u32 = 16;

/// Contrôle léger du codec (Ruling 33) : le 1er échantillon synchrone de chaque vidéo `videos`
/// dans les fragments de `fragment` (lus avec les `trex` de `movie`, au plus
/// [`MAX_CHECKED_FRAGMENTS`]) a un en-tête d'unité plausible pour le codec et la taille de
/// préfixe de son entrée dans l'init. Une entrée chiffrée n'est pas lue (MP4.ENC.01) ; une
/// vidéo sans échantillon synchrone n'est pas contrôlée.
fn check_codecs(
    fragment: &Source,
    movie: &Movie,
    videos: &[TrackConf],
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<(), OpenError> {
    let len = fragment.len();
    let mut bytes = BmffBytes::new(fragment, cancel);
    if fragment.locality() == Locality::Remote {
        bytes = bytes.read_ahead(64 << 10);
    }
    let mut reader = FragmentReader::new(Some(movie));
    let mut left: Vec<&TrackConf> = videos.iter().collect();
    let mut from = 0u64;
    let mut seen = 0u32;
    while !left.is_empty() && seen < MAX_CHECKED_FRAGMENTS && from < len {
        let Some(frag) = reader
            .next(&bytes, from, len, limits, cancel)
            .map_err(|e| read_failure(&bytes, &e))?
        else {
            break;
        };
        seen += 1;
        for traf in &frag.trafs {
            let Some(pos) = left.iter().position(|c| c.track_id == traf.track_id) else {
                continue;
            };
            let Some(sample) = traf.samples.iter().find(|s| s.sync) else {
                continue;
            };
            let conf = left.remove(pos);
            let Some(entry) = conf.entry(sample.entry) else {
                return Err(OpenError::InitIncompatible(InitMismatch::CodecMismatch {
                    track: traf.track_id,
                }));
            };
            if entry.encrypted {
                continue;
            }
            let n = sample.size.min(CODEC_PROBE_BYTES) as usize;
            let mut head = vec![0u8; n];
            match bytes.read_at(sample.offset, &mut head) {
                Ok(()) => {}
                // Échantillon hors du fichier (fragment coupé) : rien à juger.
                Err(ReadError::Eof) => continue,
                Err(e) => return Err(read_failure(&bytes, &e)),
            }
            // Longueur annoncée comparée à la taille de l'échantillon, pas à la tête lue.
            if !plausible(conf.codec, entry.length_size, &head, sample.size) {
                return Err(OpenError::InitIncompatible(InitMismatch::CodecMismatch {
                    track: traf.track_id,
                }));
            }
        }
        from = frag.range.end.max(from.saturating_add(1));
    }
    Ok(())
}

/// Vérifie que `init` (ouvert par `resolver`) est un segment d'initialisation compatible avec
/// le fragment `fragment` de pistes `tracks` (voir le module) : init lu par
/// [`read_init_movie`], pistes déclarées, codec contrôlé par [`check_codecs`].
///
/// # Errors
/// `InitIncompatible` (raison), `NotFound`, `AccessDenied`, `Io` (refus du résolveur compris),
/// `Abandoned`.
pub(crate) fn check_init(
    resolver: &dyn Resolver,
    init: &Location,
    (fragment, tracks): (&Source, &[u32]),
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<(), OpenError> {
    let src = resolver.open(init).map_err(HeadError::from)?;
    let movie = read_init_movie(&src, limits, cancel)?;
    let videos = declared_tracks(&movie, tracks).map_err(OpenError::InitIncompatible)?;
    check_codecs(fragment, &movie, &videos, limits, cancel)
}

/// L'init du fichier `path` déclare toutes les pistes `tracks` (lecture bornée comme
/// [`check_init`], sans contrôle du codec).
fn covers(path: &Path, tracks: &[u32], limits: &Limits, cancel: &AtomicBool) -> bool {
    let Ok(file) = ma_io::FileSource::open(path) else {
        return false;
    };
    read_init_movie(&Source::File(file), limits, cancel)
        .is_ok_and(|m| declared_tracks(&m, tracks).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nal_headers_checked_against_codec() {
        // H.264 : IDR (0x65) de 10 octets dans un échantillon de 14.
        let avc = [0, 0, 0, 10, 0x65, 0x88];
        assert!(plausible(Codec::H264, 4, &avc, 14));
        // Longueur au-delà de l'échantillon ; bit interdit ; type 0.
        assert!(!plausible(Codec::H264, 4, &avc, 13));
        assert!(!plausible(Codec::H264, 4, &[0, 0, 0, 1, 0xE5], 5));
        assert!(!plausible(Codec::H264, 4, &[0, 0, 0, 1, 0x60], 5));
        // Préfixe de 2 octets lu comme 4 : longueur démesurée.
        assert!(!plausible(Codec::H264, 4, &[0, 10, 0x65, 0x88, 0, 0], 12));
        // HEVC : IDR_W_RADL (19) couche 0, TemporalId 1 ; AUD (35) ; tranche TRAIL (1) refusée.
        assert!(plausible(Codec::Hevc, 4, &[0, 0, 0, 3, 0x26, 0x01], 7));
        assert!(plausible(Codec::Hevc, 4, &[0, 0, 0, 3, 0x46, 0x01], 7));
        assert!(!plausible(Codec::Hevc, 4, &[0, 0, 0, 3, 0x02, 0x01], 7));
        // `nuh_layer_id` non nul, TemporalId nul.
        assert!(!plausible(Codec::Hevc, 4, &[0, 0, 0, 3, 0x26, 0x09], 7));
        assert!(!plausible(Codec::Hevc, 4, &[0, 0, 0, 3, 0x26, 0x00], 7));
        // Une IDR H.264 lue comme HEVC (type 50) : refusée.
        assert!(!plausible(Codec::Hevc, 4, &avc, 14));
        // MPEG-2 : code de début.
        assert!(plausible(Codec::Mpeg2, 0, &[0, 0, 1, 0xB3], 4));
        assert!(!plausible(Codec::Mpeg2, 0, &[0, 0, 2, 0xB3], 4));
    }

    #[test]
    fn mismatch_params() {
        let all = [
            (InitMismatch::NotInit, "not-init", None),
            (
                InitMismatch::UnknownTrack { track: 7 },
                "unknown-track",
                Some(7),
            ),
            (InitMismatch::Codec { track: 2 }, "codec", Some(2)),
            (
                InitMismatch::CodecMismatch { track: 3 },
                "codec-mismatch",
                Some(3),
            ),
            (InitMismatch::Unreadable, "unreadable", None),
        ];
        for (m, reason, track) in all {
            assert_eq!(m.reason(), reason);
            assert_eq!(m.track(), track);
        }
    }

    #[test]
    fn suggestion_reads_at_most_the_listed_entries() {
        let dir = tempfile::tempdir().unwrap();
        let frag = dir.path().join("seg.m4s");
        std::fs::write(&frag, b"x").unwrap();
        for k in 0..(MAX_LISTED + 50) {
            std::fs::write(dir.path().join(format!("s{k:05}.m4s")), b"x").unwrap();
        }
        // Un seul candidat parmi plus de `MAX_LISTED` entrées : trouvé ou non selon l'ordre du
        // système de fichiers, jamais d'erreur ni de lecture au-delà.
        std::fs::write(dir.path().join("v_init.mp4"), b"x").unwrap();
        let s = suggest_init(&frag);
        assert!(s.is_none() || s == Some(dir.path().join("v_init.mp4")));
        // Le fragment lui-même n'est jamais suggéré.
        let own = dir.path().join("init.m4s");
        std::fs::write(&own, b"x").unwrap();
        assert_ne!(suggest_init(&own), Some(own.clone()));
    }
}
