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

use ma_bmff::{FragmentReader, Limits, ReadError, parse_movie, read_header, read_tree};
use ma_io::{HeadError, IoError, Locality, PROBE_BYTES, ReadAt, Source, read_head};

use super::bytes::BmffBytes;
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
            InitMismatch::Unreadable => "unreadable",
        }
    }

    /// Paramètre `track` de `mp4-init-incompatible` (piste en cause).
    #[must_use]
    pub fn track(&self) -> Option<u32> {
        match self {
            InitMismatch::UnknownTrack { track } | InitMismatch::Codec { track } => Some(*track),
            InitMismatch::NotInit | InitMismatch::Unreadable => None,
        }
    }
}

/// Init candidat dans le dossier d'un fragment local : `init.mp4`, `init.m4s`, puis
/// `*init*.mp4|m4s` (ordre alphabétique des noms ; casse ignorée pour la comparaison), au plus
/// [`MAX_LISTED`] entrées lues ; fichiers seulement, le fragment exclu. `None` : dossier
/// illisible ou aucun candidat.
#[must_use]
pub fn suggest_init(fragment: &Path) -> Option<PathBuf> {
    let dir = fragment.parent()?;
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let own = fragment.file_name();
    let mut best: Option<(u8, String, PathBuf)> = None;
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
        let better = best
            .as_ref()
            .is_none_or(|(r, n, _)| (rank, name) < (*r, n.as_str()));
        // Fichier (lien suivi) seulement : un dossier nommé comme un init n'en est pas un.
        if better && std::fs::metadata(entry.path()).is_ok_and(|m| m.is_file()) {
            best = Some((rank, name.to_owned(), entry.path()));
        }
    }
    best.map(|(_, _, p)| p)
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
    while seen < MAX_CHECKED_FRAGMENTS && from < len {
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

/// Vérifie que `init` (ouvert par `resolver`) est un segment d'initialisation compatible avec
/// les pistes `tracks` d'un fragment (voir le module). Seul le `moov` est lu.
///
/// # Errors
/// `InitIncompatible` (raison), `NotFound`, `AccessDenied`, `Io` (refus du résolveur compris),
/// `Abandoned`.
pub(crate) fn check_init(
    resolver: &dyn Resolver,
    init: &Location,
    tracks: &[u32],
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<(), OpenError> {
    let incompatible = |m| Err(OpenError::InitIncompatible(m));
    let src = resolver.open(init).map_err(HeadError::from)?;
    let len = src.len();
    let head = match read_head(&src, PROBE_BYTES) {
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
    let mut bytes = BmffBytes::new(&src, cancel);
    bytes.keep(0, head);
    // `moov` en tête, derrière `ftyp`, `free`, `skip`.
    let mut at = 0u64;
    let mut moov = None;
    for _ in 0..=INIT_LEAD_BOXES {
        let h = match read_header(&bytes, at, len) {
            Ok(Some(h)) => h,
            Ok(None) | Err(ReadError::Eof | ReadError::Invalid) => break,
            Err(e @ (ReadError::Cancelled | ReadError::Io { .. })) => {
                return Err(read_failure(&bytes, &e));
            }
        };
        if h.size_invalid() || h.size < u64::from(h.header_len) {
            break;
        }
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
    for &track in tracks {
        let Some(t) = movie.tracks.iter().find(|t| t.track_id == track) else {
            return incompatible(InitMismatch::UnknownTrack { track });
        };
        if &t.handler == b"vide" && video_conf(t).is_err() {
            return incompatible(InitMismatch::Codec { track });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
