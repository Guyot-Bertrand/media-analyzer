//! Lecteur HLS ([`HlsReader`]) : détection d'une playlist (`#EXTM3U` en tête), lecture du maître
//! et de **chaque** playlist média ([`open_manifest`], en parallèle sur [`NET_CONNECTIONS`]
//! requêtes, corps plafonnés à [`MAX_TEXT_BYTES`], aucun sondage de segment), puis ouverture d'une
//! variante ou d'un rendu depuis le manifeste déjà lu ([`open_variant`], décision 3).
//!
//! - **Manifeste** : le média rendu n'a pas de piste vidéo ; [`MediaFile::ott`] porte le
//!   manifeste, sans variante. Une playlist média injoignable donne [`OttVariant::error`] sans
//!   faire échouer l'ouverture.
//! - **Analyse d'office** (choix §12) : une playlist média ouverte directement, ou un maître à une
//!   seule variante vidéo, ouvre aussitôt sa variante (il faut l'espace de travail de
//!   l'ouverture, [`crate::Input::workspace`], pour le cache des segments).
//! - **Variante** : table des segments et ressource segmentée ([`SegmentedSource`], `Identity`),
//!   lue par le lecteur TS avec les discontinuités de la table (indexation et TR 101 290, même
//!   `Arc`). AES-128 : table seule, pas d'indexation (`ott-encrypted-not-indexed`, décision 10) ;
//!   SAMPLE-AES : conteneur indexé, syntaxe et décodage refusés (`ott-encrypted-no-decode`).
//! - **Rendu audio séparé** (décision 6) : table seule (`ott-audio-rendition-m9`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ma_core::{Alignment, Family, Message, MessageSink, Param, Progress, Severity};
use ma_hls::{Finding, Key, KeyMethod, MasterPlaylist, MediaPlaylist, Playlist, RenditionKind};
use ma_io::{HeadError, IoError, NetErrorKind, NotCopied, PROBE_BYTES, ReadAt, Source};
use ma_net::MAX_TEXT_BYTES;
use ma_store::{Store, StoreError, Workspace};
use ma_ts::detect_format;
use url::Url;

use super::copy::CopyOrigin;
use super::copy::open::LocalCopy;
use super::events::{manifest_events, playlist_name};
use super::manifest::{OttFormat, OttManifest, OttMedia, OttRendition, OttVariant};
use super::reconstruct::Reconstructed;
use super::table::{InitPlan, SegmentOrigin, SegmentPlan};
use super::{
    Identity, KeyInfo, MAX_SEGMENTS, NET_CONNECTIONS, OTT_PLAN_OVERFLOW, OTT_TOO_MANY_SEGMENTS,
    SegmentTable, SegmentedSource, VariantRef, shown_url,
};
use crate::bmff::{BmffExtras, BmffMedia, BmffReader, detect_bmff};
use crate::messages::{
    HLS_PLAYLIST_NOT_COPIED, HLS_PLAYLIST_UNREACHABLE, OTT_AUDIO_RENDITION_M9,
    OTT_ENCRYPTED_NO_DECODE, OTT_ENCRYPTED_NOT_INDEXED, OTT_SEGMENT_LOST,
};
use crate::readers::{TsExtras, TsReader};
use crate::registry::{
    AlignError, FormatKind, FormatReader, FrameInfo, Input, LOCATION_VARIANT, Location, MediaFile,
    OpenError, Resolver, VariantInput, read_range,
};

/// Nom du lecteur HLS ([`FormatReader::name`]) et du format ([`FormatKind::Other`]).
pub const HLS_READER: &str = "hls";
/// Sous-famille (famille `Hls`) des messages d'une variante ouverte (chiffrement, rendu).
pub const VARIANT_SUB_FAMILY: &str = "Variant";
/// Sous-famille (famille `Hls`) des messages des segments (segment absent).
pub const SEGMENTS_SUB_FAMILY: &str = "Segments";
/// Tête lue au moins pour reconnaître le format d'une variante (bien plus que les paquets que
/// demande `ma_ts::detect_format`).
const MIN_PROBE: usize = 64 << 10;
/// Tranche d'attente des playlists (observation du jeton d'annulation).
const SLICE: Duration = Duration::from_millis(50);

/// Lecteur HLS (voir le module). La variante ouverte d'office est lue par `ts` (réglages du
/// registre : analyse de transport, syntaxe, lecteur des passes de fond), ou par `bmff` pour une
/// variante fMP4 (`EXT-X-MAP`).
#[derive(Debug, Clone, Default)]
pub struct HlsReader {
    pub(crate) ts: TsReader,
    pub(crate) bmff: BmffReader,
}

impl HlsReader {
    /// Lecteur HLS dont les variantes TS sont lues par `ts` (fMP4 : lecteur BMFF par défaut).
    #[must_use]
    pub fn new(ts: TsReader) -> HlsReader {
        HlsReader {
            ts,
            bmff: BmffReader::default(),
        }
    }

    /// Variantes fMP4 lues par `bmff`.
    #[must_use]
    pub fn with_bmff(mut self, bmff: BmffReader) -> HlsReader {
        self.bmff = bmff;
        self
    }
}

/// La tête est celle d'une playlist HLS : `#EXTM3U` en tête, après un éventuel BOM UTF-8.
fn is_hls(head: &[u8]) -> bool {
    let head = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    head.starts_with(b"#EXTM3U")
}

impl FormatReader for HlsReader {
    fn name(&self) -> &'static str {
        HLS_READER
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        is_hls(head).then_some(FormatKind::Other(HLS_READER))
    }

    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        if kind != FormatKind::Other(HLS_READER) {
            return Err(OpenError::Unrecognized);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let manifest = read_manifest(
            &input.location,
            Some((&input.source, &input.head)),
            &input.resolver,
            &cancel,
        )?;
        report(&store, manifest.finding_messages());
        if let (Some(which), Some(workspace)) = (auto_variant(&manifest), input.workspace) {
            let cache = workspace.create_seg_cache().map_err(OpenError::Workspace)?;
            let vi = VariantInput {
                resolver: input.resolver,
                cache,
                cancel,
                workspace,
                reconstructed: None,
                dash_indexes: None,
            };
            return open_variant((&self.ts, &self.bmff), &manifest, which, vi, store);
        }
        Ok(Box::new(OttOnly::new(
            store,
            OttMedia {
                manifest,
                variant: None,
                table: None,
            },
            cancel,
        )))
    }
}

/// Variante ouverte d'office : celle d'une playlist média ouverte directement, ou la seule
/// variante vidéo d'un maître, si sa playlist a été lue (joignable, et copiée dans une copie
/// locale).
pub(crate) fn auto_variant(m: &OttManifest) -> Option<VariantRef> {
    let mut video = m.variants.iter().filter(|v| is_video(v));
    let first = VariantRef::Variant(video.next()?.id);
    (video.next().is_none() && m.playlist(first).is_some()).then_some(first)
}

/// Variante vidéo : une résolution, aucun `CODECS`, ou un codec vidéo dans `CODECS`.
pub(crate) fn is_video(v: &OttVariant) -> bool {
    const VIDEO: [&str; 11] = [
        "avc1", "avc3", "hvc1", "hev1", "mp4v", "vp09", "av01", "dvh1", "dvhe", "dva1", "dvav",
    ];
    v.resolution.is_some()
        || v.codecs.as_deref().is_none_or(|c| {
            c.split(',')
                .any(|c| VIDEO.iter().any(|p| c.trim().starts_with(p)))
        })
}

/// Lit le maître et les playlists médias (corps plafonnés à [`MAX_TEXT_BYTES`]), sans aucun
/// sondage de segment. Une playlist média ouverte directement donne une variante unique (0).
///
/// # Errors
/// Celles de l'ouverture du manifeste (`NotFound`, `AccessDenied`, `Io`), `Unrecognized` si ce
/// n'est pas une playlist HLS, `Abandoned` si `cancel` est levé pendant la lecture.
pub fn open_manifest(
    loc: &Location,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<Arc<OttManifest>, OpenError> {
    read_manifest(loc, None, resolver, cancel)
}

/// Emplacement d'une playlist (ou d'un MPD), contre lequel ses URI se résolvent.
pub(super) fn base_url(loc: &Location) -> Result<Url, OpenError> {
    match loc {
        Location::Url(u) => Ok(u.clone()),
        Location::File(p) => {
            let abs = if p.is_absolute() {
                p.clone()
            } else {
                std::env::current_dir()
                    .map_err(|e| OpenError::Io(IoError::Os(e)))?
                    .join(p)
            };
            Url::from_file_path(&abs)
                .map_err(|()| OpenError::Io(IoError::InvalidData(super::LOCATION_UNSUPPORTED)))
        }
        Location::Variant { .. } => Err(OpenError::Io(IoError::InvalidData(LOCATION_VARIANT))),
    }
}

/// Base des URI relatives d'une playlist lue depuis `requested` : l'URL finale de sa source
/// (après redirection, RFC 3986 §5.1.3), sinon `requested`. Règle d'origine (Rulings 11 et 36) :
/// une playlist demandée en http(s) garde une base http(s) ; toute autre URL finale est refusée
/// (`ma-net` ne suit déjà que celles-là).
pub(super) fn final_base(src: &Source, requested: &Url) -> Result<Url, IoError> {
    let refused = |_| IoError::Net {
        kind: NetErrorKind::Refused,
        url: shown_url(requested),
    };
    let last = src.final_location().map(|t| Url::parse(&t)).transpose();
    final_url(last.map_err(refused)?, requested)
}

/// [`final_base`] d'une URL finale déjà connue.
pub(super) fn final_url(last: Option<Url>, requested: &Url) -> Result<Url, IoError> {
    let web = |u: &Url| matches!(u.scheme(), "http" | "https");
    match last {
        None => Ok(requested.clone()),
        Some(u) if !web(requested) || web(&u) => Ok(u),
        Some(_) => Err(IoError::Net {
            kind: NetErrorKind::Refused,
            url: shown_url(requested),
        }),
    }
}

/// Texte d'une playlist (UTF-8, avec pertes) et base de ses URI relatives : [`read_bytes`].
fn read_text(
    loc: &Location,
    requested: &Url,
    opened: Option<(&Source, &[u8])>,
    resolver: &Arc<dyn Resolver>,
) -> Result<(String, Url), IoError> {
    let (bytes, base) = read_bytes(loc, requested, opened, resolver)?;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), base))
}

/// Octets d'une ressource (au plus [`MAX_TEXT_BYTES`]) et base de ses URI relatives
/// ([`final_base`] de `requested`) ; `opened` : source déjà ouverte et sa tête. Le décodage
/// revient à l'appelant (HLS : UTF-8 avec pertes ; DASH : `ma_dash::parse`, R4).
pub(super) fn read_bytes(
    loc: &Location,
    requested: &Url,
    opened: Option<(&Source, &[u8])>,
    resolver: &Arc<dyn Resolver>,
) -> Result<(Vec<u8>, Url), IoError> {
    let shown = shown_url(requested);
    let fresh;
    let (src, head) = if let Some((s, h)) = opened {
        (s, h)
    } else {
        fresh = resolver.open(loc)?;
        (&fresh, &[][..])
    };
    let len = src.len();
    if len > MAX_TEXT_BYTES {
        return Err(IoError::Net {
            kind: NetErrorKind::TooLarge,
            url: shown,
        });
    }
    let base = final_base(src, requested)?;
    let bytes = if head.len() as u64 == len {
        head.to_vec()
    } else {
        read_range(src, 0..len)?
    };
    Ok((bytes, base))
}

/// Genre d'échec réseau d'une erreur de lecture de playlist.
pub(crate) fn net_kind(e: &IoError) -> NetErrorKind {
    match e {
        IoError::Net { kind, .. } => kind.clone(),
        IoError::Os(os) if os.kind() == std::io::ErrorKind::NotFound => NetErrorKind::Status(404),
        IoError::Os(_) => NetErrorKind::Unreachable,
        IoError::Truncated { .. } | IoError::Modified | IoError::InvalidData(_) => {
            NetErrorKind::Protocol
        }
    }
}

/// Erreur d'ouverture du manifeste lui-même.
pub(super) fn open_error(e: IoError) -> OpenError {
    match e {
        IoError::Net {
            kind: NetErrorKind::Cancelled,
            ..
        } => OpenError::Abandoned,
        e => HeadError::from(e).into(),
    }
}

/// Playlist média lue, avec ses constats, ou son échec.
type Fetched = Result<(Arc<MediaPlaylist>, Vec<Finding>, Arc<str>), NetErrorKind>;

/// Playlist média lue et son texte, ou son échec.
type Raw = Result<(Arc<MediaPlaylist>, Vec<Finding>, Arc<str>), NetErrorKind>;

/// Playlists médias lues au plus pour un manifeste (URL distinctes) : au-delà, les variantes et
/// rendus restants ne sont pas lus (`NetErrorKind::TooLarge`, message `ott-manifest-budget`).
pub const MAX_MEDIA_PLAYLISTS: usize = 256;
/// Texte des playlists médias lu au plus pour un manifeste (somme des corps).
pub const MAX_MANIFEST_TEXT_BYTES: u64 = 64 << 20;
/// Segments analysés au plus dans les playlists médias d'un manifeste (somme).
pub const MAX_MANIFEST_SEGMENTS: u64 = 1_000_000;

fn read_manifest(
    loc: &Location,
    opened: Option<(&Source, &[u8])>,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<Arc<OttManifest>, OpenError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(OpenError::Abandoned);
    }
    let copy = resolver.local_copy();
    // URI relatives résolues contre l'URL finale (après redirection) ; l'emplacement montré
    // reste celui qui a été demandé.
    let (text, base, requested) = if let Some(read) = copy.and_then(|c| c.manifest(loc)) {
        // Copie : la playlist reçue, à son adresse ; jamais la playlist réécrite.
        let (bytes, requested, last) = read?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (text, last, requested)
    } else {
        let requested = base_url(loc)?;
        let read = read_text(loc, &requested, opened, resolver);
        let (text, base) = read.map_err(open_error)?;
        (text, base, requested)
    };
    let (playlist, findings) = ma_hls::parse(&text, &base).map_err(|_| OpenError::Unrecognized)?;
    let text: Arc<str> = Arc::from(text);
    let mut manifest = match playlist {
        Playlist::Media(media) => {
            let mut m = media_only(loc, &requested, media, findings);
            m.texts.insert("variant:0".to_string(), text);
            m
        }
        Playlist::Master(master) => {
            // Copie locale partielle : ce qui n'a pas été copié garde son URL distante (T-I4).
            let copied = matches!(loc, Location::File(p) if super::copy::read_origin(p).is_some());
            let mut m = from_master((loc, copied), &master, findings, resolver, cancel)?;
            m.texts.insert("master".to_string(), text);
            m
        }
    };
    attach_local_copy(&mut manifest, loc, copy, cancel)?;
    Ok(Arc::new(manifest))
}

/// Copie locale ouverte par sa table (`copy`), dont les textes sont déjà ceux d'origine ; sinon
/// (`NET.DL.02`, `NET.DL.03`) origine lue à côté du manifeste ouvert en fichier
/// (playlist HLS ou MPD), puis ses textes d'origine (`local_copy`, `originals`, `copy_root`,
/// R26). Rien pour un manifeste distant.
///
/// # Errors
/// `Abandoned` si `cancel` est levé pendant le relevé des originaux.
pub(super) fn attach_local_copy(
    manifest: &mut OttManifest,
    loc: &Location,
    copy: Option<&Arc<LocalCopy>>,
    cancel: &AtomicBool,
) -> Result<(), OpenError> {
    if let Some(copy) = copy {
        manifest.local_copy = Some(CopyOrigin {
            url: copy.head.url.clone(),
            live: copy.head.live,
            at: Some(copy.head.at),
        });
        manifest.copy = Some(Arc::clone(copy));
    } else if let Location::File(p) = loc {
        manifest.local_copy = super::copy::read_origin(p);
        if manifest.local_copy.is_some()
            && let Some(root) = p.parent()
        {
            manifest.originals = local_originals(manifest, p, root, cancel)?;
            manifest.copy_root = Some(root.to_path_buf());
        }
    }
    Ok(())
}

/// Playlists lues d'une copie locale (`NET.DL.02`) qui ont un texte d'origine (`<nom>.orig`) :
/// celles que la copie a réécrites. Existence seulement (un `symlink_metadata` par playlist
/// lue, annulation vue à chacune) ; fichiers dans le dossier `root` de la copie seulement ; le
/// texte est lu à la demande (revue I1/S17).
fn local_originals(
    m: &OttManifest,
    manifest: &std::path::Path,
    root: &std::path::Path,
    cancel: &AtomicBool,
) -> Result<HashMap<String, std::path::PathBuf>, OpenError> {
    let file = |uri: &str| {
        Url::parse(uri)
            .ok()
            .filter(|u| u.scheme() == "file")
            .and_then(|u| u.to_file_path().ok())
    };
    let mut wanted: Vec<(String, Option<std::path::PathBuf>)> = Vec::new();
    if m.format == OttFormat::Dash {
        // Un MPD est un seul texte (`"master"`).
        wanted.push(("master".to_owned(), Some(manifest.to_path_buf())));
    } else if m.media_only {
        wanted.push(("variant:0".to_owned(), Some(manifest.to_path_buf())));
    } else {
        wanted.push(("master".to_owned(), Some(manifest.to_path_buf())));
        for v in &m.variants {
            wanted.push((format!("variant:{}", v.id), file(&v.uri)));
        }
        for r in &m.renditions {
            wanted.push((
                format!("rendition:{}", r.id),
                r.uri.as_deref().and_then(file),
            ));
        }
    }
    let mut out = HashMap::new();
    for (key, path) in wanted {
        if cancel.load(Ordering::SeqCst) {
            return Err(OpenError::Abandoned);
        }
        if !m.texts.contains_key(&key) {
            continue;
        }
        if let Some(path) = path.filter(|p| super::copy::original_path(p, root).is_some()) {
            out.insert(key, path);
        }
    }
    Ok(out)
}

/// Manifeste d'une playlist média ouverte directement : variante unique 0.
fn media_only(
    loc: &Location,
    base: &Url,
    media: MediaPlaylist,
    findings: Vec<Finding>,
) -> OttManifest {
    let mut variant = blank_variant(0, shown_url(base));
    summarize(&mut variant, &media);
    let playlists = vec!["variant:0".to_string(); findings.len()];
    OttManifest {
        location: loc.clone(),
        format: OttFormat::Hls,
        live: variant.live,
        encrypted: variant.encryption.is_some(),
        variants: vec![variant],
        renditions: Vec::new(),
        findings,
        finding_playlists: playlists,
        variant_playlists: vec![Some(Arc::new(media))],
        rendition_playlists: Vec::new(),
        media_only: true,
        budget_skipped: 0,
        independent_segments: false,
        variant_audio: vec![None],
        texts: HashMap::new(),
        local_copy: None,
        originals: HashMap::new(),
        copy_root: None,
        copy: None,
        first_absent: false,
        messages: Vec::new(),
        dash: None,
    }
}

fn blank_variant(id: u32, uri: String) -> OttVariant {
    OttVariant {
        id,
        uri,
        bandwidth: None,
        average_bandwidth: None,
        codecs: None,
        resolution: None,
        frame_rate: None,
        segments: 0,
        duration: 0.0,
        listed: 0,
        listed_duration: 0.0,
        min_duration: 0.0,
        max_duration: 0.0,
        encryption: None,
        live: false,
        error: None,
    }
}

/// Copie à plat d'une clé (`METHOD` tel qu'écrit, URI résolue, entière).
pub(crate) fn key_info(k: &Key) -> KeyInfo {
    KeyInfo {
        method: match &k.method {
            KeyMethod::None => "NONE".to_string(),
            KeyMethod::Aes128 => "AES-128".to_string(),
            KeyMethod::SampleAes => "SAMPLE-AES".to_string(),
            KeyMethod::Other(s) => s.clone(),
        },
        uri: k.uri.as_ref().map(|u| {
            u.url()
                .map_or_else(|_| u.as_written().to_string(), |u| shown_url(&u))
        }),
        iv: k.iv,
        keyformat: k.keyformat.clone(),
    }
}

/// Première clé d'une méthode autre que `NONE` de la playlist.
pub(super) fn first_key(media: &MediaPlaylist) -> Option<KeyInfo> {
    media
        .segments
        .iter()
        .filter_map(|s| s.key.as_deref())
        .find(|k| k.method != KeyMethod::None)
        .map(key_info)
}

/// Conteneur en clair sous la clé `key` d'une playlist : sans clé, ou `SAMPLE-AES` et ses
/// variantes, qui ne chiffrent que les échantillons.
pub(super) fn clear_container(key: Option<&KeyInfo>) -> bool {
    key.is_none_or(|k| k.method.starts_with("SAMPLE-AES"))
}

/// Résumé d'une playlist média dans sa variante.
fn summarize(v: &mut OttVariant, media: &MediaPlaylist) {
    v.segments = u32::try_from(media.segments.len()).unwrap_or(u32::MAX);
    let durations = media.segments.iter().map(|s| s.duration);
    v.duration = durations.clone().sum();
    v.listed = v.segments;
    v.listed_duration = v.duration;
    v.min_duration = durations.clone().reduce(f64::min).unwrap_or(0.0);
    v.max_duration = durations.reduce(f64::max).unwrap_or(0.0);
    v.encryption = first_key(media);
    v.live = media.is_live();
}

/// Message d'une playlist média de `which` (`uri`) qui n'a pas été lue : `error` donné,
/// `hls-playlist-unreachable` avec sa raison (`HLS.CHECK.06`) ; sinon elle n'est pas dans la copie
/// locale (`hls-playlist-not-copied`, `NET.DL.02`).
fn unread_playlist(
    which: VariantRef,
    uri: &str,
    error: Option<&NetErrorKind>,
    why: Option<NotCopied>,
) -> Message {
    let m = if let Some(kind) = error {
        let (code, status) = error_code(kind);
        variant_message(OttFormat::Hls, &HLS_PLAYLIST_UNREACHABLE, Severity::Error)
            .param("error", Param::Text(code.to_string()))
            .param("status", Param::UInt(status))
    } else {
        let why = not_copied_code(why.unwrap_or(NotCopied::Unlisted));
        variant_message(OttFormat::Hls, &HLS_PLAYLIST_NOT_COPIED, Severity::Info)
            .param("reason", Param::Text(why.to_owned()))
    };
    let m = match which {
        VariantRef::Variant(n) => m.param("variant", Param::UInt(u64::from(n))),
        VariantRef::Rendition(_) => m,
    };
    m.param("playlist", Param::Text(playlist_name(which)))
        .param("uri", Param::Text(uri.to_owned()))
}

/// Manifeste d'un maître : chaque playlist média (variantes, puis rendus qui en ont une) lue en
/// parallèle ; `copied` : le maître est une copie locale sans table, où une playlist à l'URL distante
/// n'a pas été copiée (dite, jamais demandée au serveur) ; avec une table, elle seule le dit.
///
/// # Errors
/// `Abandoned` : annulé ; celles de la copie locale ([`LocalCopy::original`]).
#[allow(clippy::too_many_lines)] // une ligne par champ du manifeste
fn from_master(
    (loc, copied): (&Location, bool),
    master: &MasterPlaylist,
    findings: Vec<Finding>,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<OttManifest, OpenError> {
    let mut jobs: Vec<(String, Option<Url>)> = Vec::new();
    for (i, v) in master.variants.iter().enumerate() {
        jobs.push((format!("variant:{i}"), v.uri.url().ok()));
    }
    for (i, r) in master.renditions.iter().enumerate() {
        jobs.push((
            format!("rendition:{i}"),
            r.uri.as_ref().and_then(|u| u.url().ok()),
        ));
    }
    let absent = |u: &Option<Url>| {
        u.as_ref().and_then(|u| match resolver.local_copy() {
            Some(copy) => copy.lacks(u),
            None => {
                (copied && matches!(u.scheme(), "http" | "https")).then_some(NotCopied::Unlisted)
            }
        })
    };
    let urls: Vec<Option<Url>> = jobs
        .iter()
        .map(|(_, u)| u.clone().filter(|_| absent(u).is_none()))
        .collect();
    let (mut fetched, skipped) = fetch_all(&urls, resolver, cancel)?;
    let mut messages = Vec::new();
    // Une playlist hors budget est comptée par `ott-manifest-budget`, pas dite injoignable.
    let mut unread = |slot: usize, which: VariantRef, uri: &str, error: Option<&NetErrorKind>| {
        let why = absent(&jobs[slot].1);
        if why.is_some() || (error.is_some() && !skipped[slot]) {
            messages.push(unread_playlist(which, uri, error, why));
        }
    };
    let mut all_findings = findings;
    let mut playlists = vec!["master".to_string(); all_findings.len()];
    let mut variants = Vec::with_capacity(master.variants.len());
    let mut variant_playlists = Vec::with_capacity(master.variants.len());
    let mut live = false;
    let mut encrypted = master
        .session_keys
        .iter()
        .any(|k| k.method != KeyMethod::None);
    let mut texts: HashMap<String, Arc<str>> = HashMap::new();
    let mut take =
        |slot: usize, name: &str, out: &mut Vec<Option<Arc<MediaPlaylist>>>| match fetched[slot]
            .take()
        {
            Some(Ok((media, f, text))) => {
                texts.insert(name.to_string(), text);
                playlists.extend(std::iter::repeat_n(name.to_string(), f.len()));
                all_findings.extend(f);
                out.push(Some(media));
                None
            }
            Some(Err(kind)) => {
                out.push(None);
                Some(kind)
            }
            None => {
                out.push(None);
                None
            }
        };
    for (i, v) in master.variants.iter().enumerate() {
        let id = u32::try_from(i).unwrap_or(u32::MAX);
        let uri = v
            .uri
            .url()
            .map_or_else(|_| v.uri.as_written().to_string(), |u| shown_url(&u));
        let mut ov = blank_variant(id, uri);
        ov.bandwidth = v.bandwidth;
        ov.average_bandwidth = v.average_bandwidth;
        ov.codecs.clone_from(&v.codecs);
        ov.resolution = v.resolution;
        ov.frame_rate = v.frame_rate;
        ov.error = take(i, &jobs[i].0, &mut variant_playlists);
        if jobs[i].1.is_none() {
            // URI qui ne se résout pas : variante injoignable, jamais choisie d'office.
            ov.error = Some(NetErrorKind::Protocol);
        }
        unread(i, VariantRef::Variant(id), &ov.uri, ov.error.as_ref());
        if let Some(Some(media)) = variant_playlists.last() {
            summarize(&mut ov, media);
        }
        live |= ov.live;
        encrypted |= ov.encryption.is_some();
        variants.push(ov);
    }
    let mut renditions = Vec::with_capacity(master.renditions.len());
    let mut rendition_playlists = Vec::with_capacity(master.renditions.len());
    let n = master.variants.len();
    for (i, r) in master.renditions.iter().enumerate() {
        let id = u32::try_from(i).unwrap_or(u32::MAX);
        let uri = r.uri.as_ref().map(|u| {
            u.url()
                .map_or_else(|_| u.as_written().to_string(), |u| shown_url(&u))
        });
        let error = take(n + i, &jobs[n + i].0, &mut rendition_playlists);
        unread(
            n + i,
            VariantRef::Rendition(id),
            uri.as_deref().unwrap_or_default(),
            error.as_ref(),
        );
        if let Some(Some(media)) = rendition_playlists.last() {
            live |= media.is_live();
            encrypted |= first_key(media).is_some();
        }
        renditions.push(OttRendition {
            id,
            kind: r.kind,
            group_id: r.group_id.clone(),
            name: r.name.clone(),
            language: r.language.clone(),
            default: r.default,
            autoselect: r.autoselect,
            uri,
            error,
        });
    }
    Ok(OttManifest {
        location: loc.clone(),
        format: OttFormat::Hls,
        live,
        encrypted,
        variants,
        renditions,
        findings: all_findings,
        finding_playlists: playlists,
        variant_playlists,
        rendition_playlists,
        media_only: false,
        budget_skipped: u32::try_from(skipped.iter().filter(|&&k| k).count()).unwrap_or(u32::MAX),
        independent_segments: master.independent_segments,
        variant_audio: master.variants.iter().map(|v| v.audio.clone()).collect(),
        texts,
        local_copy: None,
        originals: HashMap::new(),
        copy_root: None,
        copy: None,
        first_absent: false,
        messages,
        dash: None,
    })
}

/// Lit et analyse une playlist média.
///
/// # Errors
/// Celles de la copie locale : un manifeste reçu qui a changé la fait refuser entière.
fn fetch_one(resolver: &Arc<dyn Resolver>, url: &Url) -> Result<Raw, OpenError> {
    let loc = Location::Url(url.clone());
    let read = match resolver.local_copy().and_then(|c| c.manifest(&loc)) {
        Some(read) => {
            let (bytes, _, last) = read?;
            Ok((String::from_utf8_lossy(&bytes).into_owned(), last))
        }
        None => read_text(&loc, url, None, resolver),
    };
    let (text, base) = match read {
        Ok(r) => r,
        Err(e) => return Ok(Err(net_kind(&e))),
    };
    Ok(match ma_hls::parse(&text, &base) {
        Ok((Playlist::Media(m), f)) => Ok((Arc::new(m), f, Arc::from(text))),
        Ok((Playlist::Master(_), _)) | Err(_) => Err(NetErrorKind::Protocol),
    })
}

/// Budget de lecture des playlists médias d'un manifeste (Ruling 14) : texte et segments
/// cumulés. Une playlist qui le dépasse, et toutes celles qui restent, ne sont pas retenues.
#[derive(Default)]
struct Budget {
    text: u64,
    segments: u64,
    exceeded: bool,
}

impl Budget {
    /// Retient `r` si le budget le permet ; sinon `TooLarge` (et le budget est épuisé).
    fn admit(&mut self, r: Raw) -> Fetched {
        if self.exceeded {
            return Err(NetErrorKind::TooLarge);
        }
        let (media, findings, body) = r?;
        let text = self.text.saturating_add(body.len() as u64);
        let segments = self.segments.saturating_add(media.segments.len() as u64);
        if text > MAX_MANIFEST_TEXT_BYTES || segments > MAX_MANIFEST_SEGMENTS {
            self.exceeded = true;
            return Err(NetErrorKind::TooLarge);
        }
        (self.text, self.segments) = (text, segments);
        Ok((media, findings, body))
    }
}

/// Lectures à faire pour [`fetch_all`].
struct Plan {
    /// Résultat par entrée (`TooLarge` déjà posé au-delà de [`MAX_MEDIA_PLAYLISTS`]).
    out: Vec<Option<Fetched>>,
    /// Entrées à lire : première de chaque URL distincte, dans la limite.
    todo: Vec<(usize, Url)>,
    /// `(entrée, première entrée de la même URL)` : résultat recopié.
    copies: Vec<(usize, usize)>,
    /// Entrées non lues faute de budget.
    skipped: Vec<bool>,
}

fn plan_fetches(urls: &[Option<Url>]) -> Plan {
    let mut plan = Plan {
        out: (0..urls.len()).map(|_| None).collect(),
        todo: Vec::new(),
        copies: Vec::new(),
        skipped: vec![false; urls.len()],
    };
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (i, u) in urls.iter().enumerate() {
        let Some(u) = u else { continue };
        if let Some(&j) = first.get(u.as_str()) {
            plan.copies.push((i, j));
        } else {
            first.insert(u.as_str(), i);
            if plan.todo.len() < MAX_MEDIA_PLAYLISTS {
                plan.todo.push((i, u.clone()));
            } else {
                plan.out[i] = Some(Err(NetErrorKind::TooLarge));
                plan.skipped[i] = true;
            }
        }
    }
    plan
}

/// Lit les playlists `urls` (`None` : rien à lire) sur [`NET_CONNECTIONS`] fils ; rend un
/// résultat par entrée (`None` pour une entrée sans URL) et si elle n'a pas été lue faute de
/// budget. Une URL répétée n'est lue qu'une fois (ses constats vont à sa première
/// entrée). Au plus [`MAX_MEDIA_PLAYLISTS`] URL lues, [`MAX_MANIFEST_TEXT_BYTES`] octets de
/// texte et [`MAX_MANIFEST_SEGMENTS`] segments en tout : au-delà, les entrées restantes valent
/// `TooLarge` et plus aucune requête ne part. Annulé : `Abandoned`, sans attendre les fils (ils
/// finissent leur requête en cours, bornée par les délais du client, puis s'arrêtent).
fn fetch_all(
    urls: &[Option<Url>],
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<(Vec<Option<Fetched>>, Vec<bool>), OpenError> {
    let Plan {
        mut out,
        todo,
        copies,
        mut skipped,
    } = plan_fetches(urls);
    let mut budget = Budget::default();
    let expected = todo.len();
    let queue = Arc::new(Mutex::new(todo.into_iter()));
    let (tx, rx) = mpsc::channel::<(usize, Result<Raw, OpenError>)>();
    for _ in 0..NET_CONNECTIONS.min(expected) {
        let queue = Arc::clone(&queue);
        let tx = tx.clone();
        let resolver = Arc::clone(resolver);
        let spawned = std::thread::Builder::new()
            .name("ma-hls-playlist".into())
            .spawn(move || {
                loop {
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                    let Some((i, url)) = next else { break };
                    if tx.send((i, fetch_one(&resolver, &url))).is_err() {
                        break;
                    }
                }
            });
        // Fil refusé par le système : les autres (ou le fil appelant, plus bas) prennent la
        // file.
        drop(spawned);
    }
    drop(tx);
    let mut got = 0;
    // Budget épuisé : la file est vidée (plus aucune requête), ses entrées valent `TooLarge`.
    let drain = |out: &mut Vec<Option<Fetched>>, skipped: &mut Vec<bool>| -> usize {
        let rest: Vec<(usize, Url)> = queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_ref()
            .collect();
        for &(i, _) in &rest {
            out[i] = Some(Err(NetErrorKind::TooLarge));
            skipped[i] = true;
        }
        rest.len()
    };
    while got < expected {
        if cancel.load(Ordering::SeqCst) {
            return Err(OpenError::Abandoned);
        }
        match rx.recv_timeout(SLICE) {
            Ok((i, r)) => {
                let was = budget.exceeded;
                let r = budget.admit(r?);
                skipped[i] = matches!(r, Err(NetErrorKind::TooLarge)) && budget.exceeded;
                out[i] = Some(r);
                got += 1;
                if budget.exceeded && !was {
                    got += drain(&mut out, &mut skipped);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // Aucun fil n'a pu partir : lecture sur le fil appelant.
                let rest: Vec<(usize, Url)> = queue
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .by_ref()
                    .collect();
                for (i, url) in rest {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(OpenError::Abandoned);
                    }
                    let r = if budget.exceeded {
                        Err(NetErrorKind::TooLarge)
                    } else {
                        budget.admit(fetch_one(resolver, &url)?)
                    };
                    skipped[i] = budget.exceeded;
                    out[i] = Some(r);
                }
                break;
            }
        }
    }
    for (i, j) in copies {
        out[i] = out[j].as_ref().map(|r| match r {
            Ok((media, _, text)) => Ok((Arc::clone(media), Vec::new(), Arc::clone(text))),
            Err(k) => Err(k.clone()),
        });
        skipped[i] = skipped[j];
    }
    Ok((out, skipped))
}

// ------------------------------------------------------------------ variante

/// Plan des segments d'une playlist média. Une clé de la playlist (déjà partagée par `ma_hls`)
/// donne une seule [`KeyInfo`], partagée par tous ses segments.
pub(crate) fn plan_of(media: &MediaPlaylist) -> Vec<SegmentPlan> {
    let mut start = 0.0;
    let mut out = Vec::with_capacity(media.segments.len());
    // Clé du cache : l'adresse de la `Key` partagée (`Arc::as_ptr`). Sûr : `media` emprunté
    // survit à la table, aucune `Key` n'est libérée (ni son adresse réutilisée) pendant la boucle,
    // et le pointeur n'est jamais déréférencé.
    let mut keys: HashMap<*const Key, Arc<KeyInfo>> = HashMap::new();
    for s in &media.segments {
        // Résolution vérifiée à la lecture ; une URI qui ne se résoudrait plus reste listée,
        // injoignable (schéma refusé par le résolveur).
        let uri = super::cited(&s.uri).unwrap_or_else(|_| {
            Url::parse("invalid:segment").unwrap_or_else(|_| (**s.uri.base()).clone())
        });
        out.push(SegmentPlan {
            seq: s.seq,
            uri,
            origin: SegmentOrigin::Listed { line: s.line },
            declared_start: Some(start),
            declared_duration: Some(s.duration),
            byterange: s.byterange,
            discontinuity: s.discontinuity,
            gap: s.gap,
            init: None,
            dash: None,
            key: s
                .key
                .as_ref()
                .filter(|k| k.method != KeyMethod::None)
                .map(|k| {
                    Arc::clone(
                        keys.entry(Arc::as_ptr(k))
                            .or_insert_with(|| Arc::new(key_info(k))),
                    )
                }),
        });
        start += s.duration;
    }
    out
}

/// Sections d'initialisation d'une playlist média (`EXT-X-MAP`) : une entrée par changement
/// d'init dans l'ordre des segments (un init repris plus loin est une autre entrée : ses octets
/// sont replacés devant ce segment), et celle de chaque segment (`None` sans `EXT-X-MAP` en
/// vigueur). Liste vide : playlist sans `EXT-X-MAP` (TS).
pub(crate) fn inits_of(media: &MediaPlaylist) -> (Vec<Option<u32>>, Vec<InitPlan>) {
    let mut inits: Vec<InitPlan> = Vec::new();
    let mut prev: Option<&ma_hls::MapRef> = None;
    let mut of = Vec::with_capacity(media.segments.len());
    for s in &media.segments {
        let Some(map) = s.map.as_deref() else {
            prev = None;
            of.push(None);
            continue;
        };
        if prev != Some(map) {
            // Résolution vérifiée à la lecture ; refusée (règle d'origine) : injoignable.
            let uri = super::cited(&map.uri).unwrap_or_else(|_| {
                Url::parse("invalid:init").unwrap_or_else(|_| (**map.uri.base()).clone())
            });
            inits.push(InitPlan {
                uri,
                byterange: map.byterange,
            });
        }
        prev = Some(map);
        of.push(u32::try_from(inits.len() - 1).ok());
    }
    (of, inits)
}

/// Envoie `msgs` au rapport de l'indexation de `store` (sans attendre leur validation).
pub(crate) fn report(store: &Arc<Store>, msgs: Vec<Message>) {
    if msgs.is_empty() {
        return;
    }
    let mut sink = store.message_sink();
    for m in msgs {
        sink.push(m);
    }
}

/// Message d'un rendu, d'un chiffrement, de la famille du manifeste (R6).
pub(super) fn variant_message(
    format: OttFormat,
    def: &'static ma_core::MsgDef,
    severity: Severity,
) -> Message {
    Message::new(def, severity, format.family(), VARIANT_SUB_FAMILY)
}

/// Cause d'une absence dans une copie locale, dans les sélecteurs `error` et `reason`.
fn not_copied_code(why: NotCopied) -> &'static str {
    match why {
        NotCopied::Unlisted => "not-copied",
        NotCopied::Pending => "not-copied-pending",
        NotCopied::NotMedia => "not-copied-not-media",
        NotCopied::Unreadable => "not-copied-unreadable",
        NotCopied::Place => "not-copied-place",
    }
}

/// Code du genre d'échec dans `ott-segment-lost` (sélecteur du catalogue).
pub(crate) fn error_code(kind: &NetErrorKind) -> (&'static str, u64) {
    match kind {
        NetErrorKind::Unreachable => ("unreachable", 0),
        NetErrorKind::Timeout => ("timeout", 0),
        NetErrorKind::Status(n) => ("status", u64::from(*n)),
        NetErrorKind::Certificate => ("certificate", 0),
        NetErrorKind::Protocol => ("protocol", 0),
        NetErrorKind::TooLarge => ("too-large", 0),
        NetErrorKind::Cancelled => ("cancelled", 0),
        NetErrorKind::Refused => ("refused", 0),
        NetErrorKind::NotCopied(why) => (not_copied_code(*why), 0),
        NetErrorKind::CopyAltered => ("copy-altered", 0),
    }
}

/// Gravité d'une ressource du manifeste qui n'a pas été lue : une erreur, sauf si la copie locale ne
/// l'a pas (copie interrompue) : ce n'est pas un défaut du contenu.
pub(super) fn lost_severity(kind: &NetErrorKind) -> Severity {
    match kind {
        NetErrorKind::NotCopied(_) => Severity::Info,
        _ => Severity::Error,
    }
}

/// Segments absents d'une table déjà signalés (`ott-segment-lost`, une fois chacun).
pub(crate) struct LostSegments {
    table: Arc<SegmentTable>,
    seen: Vec<bool>,
    /// Famille des messages : celle du manifeste (R6).
    family: Family,
}

impl LostSegments {
    pub(crate) fn new(table: Arc<SegmentTable>) -> LostSegments {
        let n = table.len() as usize;
        LostSegments {
            family: table.format().family(),
            table,
            seen: vec![false; n],
        }
    }

    /// Messages des segments passés à `Missing` depuis l'appel précédent, puis ceux de la table
    /// (`store-cache-full`). Un segment déclaré absent (`EXT-X-GAP`) n'en a pas ; un segment
    /// reconstitué, hors du manifeste, n'est qu'une information.
    pub(crate) fn drain(&mut self) -> Vec<Message> {
        let mut out = Vec::new();
        for (i, seen) in self.seen.iter_mut().enumerate() {
            if *seen {
                continue;
            }
            let i = u32::try_from(i).unwrap_or(u32::MAX);
            let super::SegmentState::Missing { kind } = self.table.state(i) else {
                continue;
            };
            *seen = true;
            let fixed = self.table.fixed(i);
            if fixed.gap {
                continue;
            }
            let (code, status) = error_code(&kind);
            let severity = if fixed.origin == SegmentOrigin::Reconstructed {
                Severity::Info
            } else {
                lost_severity(&kind)
            };
            let mut m = Message::new(
                &OTT_SEGMENT_LOST,
                severity,
                self.family,
                SEGMENTS_SUB_FAMILY,
            )
            .param("number", Param::UInt(fixed.shown_number()))
            .param("error", Param::Text(code.to_string()))
            .param("status", Param::UInt(status))
            .param("segment", Param::UInt(u64::from(i)))
            .param("uri", Param::Text(shown_url(&fixed.url)));
            if !fixed.virt.is_empty() {
                m = m.at(fixed.virt.start);
            }
            out.push(m);
        }
        out.extend(self.table.take_messages());
        out
    }

    /// Messages de la table seuls (`store-cache-full`), sans attendre la fin de la passe.
    pub(crate) fn table_messages(&self) -> Vec<Message> {
        self.table.take_messages()
    }
}

/// Plan d'une variante : segments reconstitués (1re phase du contrôle, décision 12) avant,
/// listés, reconstitués après ; ses inits (fMP4) ; nombre de segments reconstitués avant. Un
/// segment reconstitué prend l'init du 1er (avant) ou du dernier (après) segment listé.
fn variant_plan(
    playlist: &MediaPlaylist,
    reconstructed: Option<&Reconstructed>,
) -> (Vec<SegmentPlan>, Vec<InitPlan>, usize) {
    let (seg_inits, inits) = inits_of(playlist);
    let first_init = seg_inits.first().copied().flatten();
    let last_init = seg_inits.last().copied().flatten();
    let with_init = |init: Option<u32>| {
        move |mut p: SegmentPlan| {
            p.init = init;
            p
        }
    };
    let mut plan: Vec<SegmentPlan> = reconstructed
        .map(|r| {
            r.before
                .iter()
                .cloned()
                .map(with_init(first_init))
                .collect()
        })
        .unwrap_or_default();
    let before = plan.len();
    plan.extend(
        plan_of(playlist)
            .into_iter()
            .zip(seg_inits)
            .map(|(p, init)| with_init(init)(p)),
    );
    if let Some(r) = reconstructed {
        plan.extend(r.after.iter().cloned().map(with_init(last_init)));
    }
    (plan, inits, before)
}

/// Ouvre la variante ou le rendu `which` de `manifest` depuis le modèle déjà lu (aucune
/// relecture de playlist, décision 3). Voir le module ; un MPD est lu par
/// [`super::dash::open_representation`].
pub(crate) fn open_variant(
    (ts, bmff): (&TsReader, &BmffReader),
    manifest: &Arc<OttManifest>,
    which: VariantRef,
    input: VariantInput,
    store: Arc<Store>,
) -> Result<Box<dyn MediaFile>, OpenError> {
    if manifest.format == OttFormat::Dash {
        return super::dash::open_representation((ts, bmff), manifest, which, input, store);
    }
    let variant_message = |def, severity| variant_message(manifest.format, def, severity);
    let (playlist, rendition) = playlist_of(manifest, which)?;
    let ott = |table: Option<Arc<SegmentTable>>| OttMedia {
        manifest: Arc::clone(manifest),
        variant: Some(which),
        table,
    };
    let only = |store: Arc<Store>, table, msgs: Vec<Message>, cancel: Arc<AtomicBool>| {
        report(&store, msgs);
        Ok(Box::new(OttOnly::new(store, ott(table), cancel)) as Box<dyn MediaFile>)
    };
    let (plan, inits, before) = variant_plan(&playlist, input.reconstructed.as_deref());
    let fmp4 = !inits.is_empty();
    let count = plan.len();
    let too_many = || {
        variant_message(&OTT_TOO_MANY_SEGMENTS, Severity::Error)
            .param("count", Param::UInt(count as u64))
            .param("max", Param::UInt(u64::from(MAX_SEGMENTS)))
    };
    if count > MAX_SEGMENTS as usize {
        return only(store, None, vec![too_many()], input.cancel);
    }
    let built = SegmentedSource::build_with_inits(
        plan,
        inits,
        Arc::clone(&input.resolver),
        Arc::clone(&input.cache),
        Arc::new(Identity),
        Arc::clone(&input.cancel),
    );
    let (src, table) = match built {
        Ok(b) => b,
        Err(IoError::InvalidData(id)) if id == OTT_PLAN_OVERFLOW.id => {
            let m = variant_message(&OTT_PLAN_OVERFLOW, Severity::Error);
            return only(store, None, vec![m], input.cancel);
        }
        Err(IoError::InvalidData(id)) if id == OTT_TOO_MANY_SEGMENTS.id => {
            return only(store, None, vec![too_many()], input.cancel);
        }
        Err(_) if input.cancel.load(Ordering::SeqCst) => return Err(OpenError::Abandoned),
        Err(e) => return Err(open_error(e)),
    };
    // Événements déclarés dans la playlist (SEG.EVENT.02), pour toute variante qui a sa table
    // (rendu audio et variante chiffrée compris). Erreur de la base : rien à relever (base
    // jetée).
    let (events, msgs) = manifest_events(&playlist, &table, which);
    let _ = store.put_events(events);
    report(&store, msgs);
    if let Some(r) = rendition {
        let mut msgs = LostSegments::new(Arc::clone(&table)).drain();
        if r.kind == RenditionKind::Audio {
            msgs.push(
                variant_message(&OTT_AUDIO_RENDITION_M9, Severity::Info)
                    .param("name", Param::Text(r.name.clone())),
            );
        }
        return only(store, Some(table), msgs, input.cancel);
    }
    let key = first_key(&playlist);
    let sample_aes = key.is_some() && clear_container(key.as_ref());
    if let Some(k) = key.as_ref().filter(|_| !sample_aes) {
        // AES-128 (ou méthode inconnue) : conteneur chiffré, rien n'est indexé (décision 10).
        let mut msgs = LostSegments::new(Arc::clone(&table)).drain();
        msgs.push(
            variant_message(&OTT_ENCRYPTED_NOT_INDEXED, Severity::Warning)
                .param("method", Param::Text(k.method.clone())),
        );
        return only(store, Some(table), msgs, input.cancel);
    }
    if let Some(k) = &key {
        let m = variant_message(&OTT_ENCRYPTED_NO_DECODE, Severity::Warning);
        report(
            &store,
            vec![m.param("method", Param::Text(k.method.clone()))],
        );
    }
    if fmp4 {
        let extras = BmffExtras {
            iframes_only: playlist.iframes_only,
            table: Arc::clone(&table),
            ott: Some(ott(Some(Arc::clone(&table)))),
            session: input.cancel,
            soft_boundaries: soft_boundaries(&table, before),
        };
        return open_fmp4(src, &table, (input.workspace, extras), store, bmff);
    }
    let kind = probe_variant(&src, &table)?;
    let extras = TsExtras {
        discontinuities: table.discontinuities(),
        soft_boundaries: soft_boundaries(&table, before),
        workspace: Some(Arc::clone(&input.workspace)),
        ott: Some(ott(Some(Arc::clone(&table)))),
        session: Some(input.cancel),
        encrypted: sample_aes,
    };
    ts.open_media(Source::Segmented(Arc::new(src)), kind, store, extras)
}

/// Limites qui touchent un segment reconstitué (HLS.RECON.06) : octet virtuel de début de chaque
/// segment reconstitué, et du 1er segment listé quand des segments reconstitués le précèdent
/// (`before` lignes avant lui). Lues par les messages seulement (gravité et marque).
pub(super) fn soft_boundaries(table: &SegmentTable, before: usize) -> Arc<[u64]> {
    let mut out: Vec<u64> = (0..table.len())
        .filter(|&i| {
            (before > 0 && i as usize == before)
                || table.fixed(i).origin == SegmentOrigin::Reconstructed
        })
        .map(|i| table.fixed(i).virt.start)
        .collect();
    out.sort_unstable();
    out.dedup();
    Arc::from(out)
}

/// Segments perdus au plus pendant la lecture de la tête d'une variante : au-delà, la variante
/// est refusée (erreur du dernier).
const PROBE_MAX_LOST: usize = 16;

/// Refus d'une variante sans aucun octet : une copie locale qui a perdu tous ses fichiers est en cause, pas
/// son contenu.
fn nothing(table: &SegmentTable) -> OpenError {
    let first = (!table.is_empty()).then(|| (table.state(0), table.fixed(0)));
    match first {
        Some((super::SegmentState::Missing { kind }, seg)) if table.is_settled(0) => {
            OpenError::Io(IoError::Net {
                kind,
                url: seg.url.to_string(),
            })
        }
        _ => OpenError::Empty,
    }
}

/// Format TS d'une variante, lu dans sa tête : segment par segment, chaque lecture bornée au
/// segment lu, jusqu'à [`MIN_PROBE`] octets (au plus `PROBE_BYTES`). Un segment perdu (réponse
/// en échec, même après un HEAD réussi) ne fait pas échouer la variante (`SEG.MISSING.01`) : les
/// octets déjà lus sont essayés, sinon la lecture reprend au segment suivant
/// (`ReadAt::resume_point`, qui marque le segment perdu et sa discontinuité), et le début du TS
/// est cherché à partir de là. Seuls l'annulation, plus de [`PROBE_MAX_LOST`] segments perdus ou
/// une variante sans segment lisible la refusent.
pub(super) fn probe_variant(
    src: &SegmentedSource,
    table: &SegmentTable,
) -> Result<FormatKind, OpenError> {
    let total = table.total_len();
    if total == 0 {
        return Err(nothing(table));
    }
    let detected = |head: &[u8], base: u64| {
        detect_format(head).map(|(format, start)| FormatKind::Ts {
            format,
            start: base + start as u64,
        })
    };
    let mut head: Vec<u8> = Vec::new();
    let mut base = 0u64;
    let mut at = 0u64;
    let mut lost = 0usize;
    while head.len() < MIN_PROBE && at < total {
        let Some(i) = table.locate(at) else {
            break;
        };
        let seg_end = table.fixed(i).virt.end;
        let room = (PROBE_BYTES - head.len()) as u64;
        let end = seg_end.min(at.saturating_add(room));
        let mut buf = vec![0u8; usize::try_from(end - at).unwrap_or(0)];
        match read_full(src, at, &mut buf) {
            Ok(n) => {
                if head.is_empty() {
                    base = at;
                }
                head.extend_from_slice(&buf[..n]);
                if n < buf.len() {
                    break;
                }
                at = end;
            }
            Err(e) => {
                if matches!(
                    &e,
                    IoError::Net {
                        kind: NetErrorKind::Cancelled,
                        ..
                    }
                ) {
                    return Err(OpenError::Abandoned);
                }
                if let Some(kind) = detected(&head, base) {
                    return Ok(kind);
                }
                lost += 1;
                match src.resume_point(at) {
                    Some(next) if lost <= PROBE_MAX_LOST && next > at => {
                        head.clear();
                        at = next;
                    }
                    _ => return Err(open_error(e)),
                }
            }
        }
    }
    detected(&head, base).ok_or(OpenError::Unrecognized)
}

/// Plan d'un seul segment (MP4.FRAG.01) : le fragment `fragment` précédé de l'init `init`, sans
/// playlist (segment 0, ligne 0, aucune durée déclarée, aucune clé).
pub(crate) fn single_segment_plan(fragment: Url, init: Url) -> (Vec<SegmentPlan>, Vec<InitPlan>) {
    let seg = SegmentPlan {
        seq: 0,
        uri: fragment,
        origin: SegmentOrigin::Listed { line: 0 },
        declared_start: None,
        declared_duration: None,
        byterange: None,
        discontinuity: false,
        gap: false,
        key: None,
        init: Some(0),
        dash: None,
    };
    (
        vec![seg],
        vec![InitPlan {
            uri: init,
            byterange: None,
        }],
    )
}

/// Fragment seul rouvert avec l'init désigné (`Registry::open_with_init`) : variante d'un seul
/// segment ([`single_segment_plan`]) lue par le lecteur BMFF `bmff`, sans partie OTT (aucun
/// manifeste) ; ressource segmentée sur le résolveur, le cache et le jeton de `input`.
///
/// # Errors
/// `Abandoned` (jeton levé), celles du dimensionnement et de [`probe_bmff`].
pub(crate) fn open_single_fmp4(
    bmff: &BmffReader,
    fragment: Url,
    init: Url,
    input: VariantInput,
    store: Arc<Store>,
) -> Result<Box<dyn MediaFile>, OpenError> {
    let (plan, inits) = single_segment_plan(fragment, init);
    let built = SegmentedSource::build_with_inits(
        plan,
        inits,
        Arc::clone(&input.resolver),
        Arc::clone(&input.cache),
        Arc::new(Identity),
        Arc::clone(&input.cancel),
    );
    let (src, table) = match built {
        Ok(b) => b,
        Err(_) if input.cancel.load(Ordering::SeqCst) => return Err(OpenError::Abandoned),
        Err(e) => return Err(open_error(e)),
    };
    let extras = BmffExtras {
        iframes_only: false,
        table: Arc::clone(&table),
        ott: None,
        session: input.cancel,
        soft_boundaries: Arc::from([]),
    };
    open_fmp4(src, &table, (input.workspace, extras), store, bmff)
}

/// Variante fMP4 lue par le lecteur BMFF `bmff` : tête ([`probe_bmff`]), puis indexation de la
/// ressource segmentée `src` (init puis fragments) avec `extras`.
///
/// # Errors
/// Celles de [`probe_bmff`].
pub(super) fn open_fmp4(
    src: SegmentedSource,
    table: &SegmentTable,
    (workspace, extras): (Arc<Workspace>, BmffExtras),
    store: Arc<Store>,
    bmff: &BmffReader,
) -> Result<Box<dyn MediaFile>, OpenError> {
    let (head, kind) = probe_bmff(&src, table)?;
    let src = (Source::Segmented(Arc::new(src)), head);
    let media = BmffMedia::start_with(src, kind, store, bmff, (Some(workspace), Some(extras)));
    Ok(Box::new(media))
}

/// Tête d'une variante fMP4 (au plus `PROBE_BYTES` octets, jusqu'à la fin de son 1er morceau :
/// l'init en tête, sinon le 1er segment) et sa forme BMFF.
///
/// # Errors
/// `Empty` (aucun octet), `Abandoned` (annulée), celle de la lecture, `Unrecognized` (tête qui
/// n'est pas du BMFF).
fn probe_bmff(
    src: &SegmentedSource,
    table: &SegmentTable,
) -> Result<(Vec<u8>, crate::bmff::BmffKind), OpenError> {
    let total = table.total_len();
    if total == 0 {
        return Err(nothing(table));
    }
    let first_end = table
        .inits()
        .first()
        .filter(|x| x.virt.start == 0 && !x.virt.is_empty())
        .map(|x| x.virt.end)
        .or_else(|| table.segment_from(0).map(|i| table.fixed(i).virt.end))
        .unwrap_or(total);
    let n = usize::try_from(first_end.min(PROBE_BYTES as u64)).unwrap_or(PROBE_BYTES);
    let mut head = vec![0u8; n];
    let got = read_full(src, 0, &mut head).map_err(|e| match e {
        IoError::Net {
            kind: NetErrorKind::Cancelled,
            ..
        } => OpenError::Abandoned,
        e => open_error(e),
    })?;
    head.truncate(got);
    let kind = detect_bmff(&head).ok_or(OpenError::Unrecognized)?;
    Ok((head, kind))
}

/// Lit `buf` à `offset` jusqu'au bout ou à la fin de la source ; rend les octets lus.
fn read_full(src: &SegmentedSource, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
    let mut done = 0;
    while done < buf.len() {
        match src.read_at(offset + done as u64, &mut buf[done..])? {
            0 => break,
            n => done += n,
        }
    }
    Ok(done)
}

/// Playlist média de la variante ou du rendu `which` (et le rendu), lue à l'ouverture du
/// manifeste. Non lue sans erreur : absente de la copie locale ouverte ([`from_master`]).
pub(crate) fn playlist_of(
    manifest: &OttManifest,
    which: VariantRef,
) -> Result<(Arc<MediaPlaylist>, Option<&OttRendition>), OpenError> {
    let unread = |error: &Option<NetErrorKind>, uri: &str| match error {
        Some(kind) => OpenError::Io(IoError::Net {
            kind: kind.clone(),
            url: uri.to_owned(),
        }),
        None if manifest.local_copy.is_some() => OpenError::NotCopied,
        None => OpenError::NotFound,
    };
    Ok(match which {
        VariantRef::Variant(n) => {
            let v = manifest
                .variants
                .get(n as usize)
                .ok_or(OpenError::NotFound)?;
            let p = manifest
                .variant_playlists
                .get(n as usize)
                .cloned()
                .flatten();
            (p.ok_or_else(|| unread(&v.error, &v.uri))?, None)
        }
        VariantRef::Rendition(n) => {
            let r = manifest
                .renditions
                .get(n as usize)
                .ok_or(OpenError::NotFound)?;
            let p = manifest
                .rendition_playlists
                .get(n as usize)
                .cloned()
                .flatten();
            let p = match &r.uri {
                Some(uri) => p.ok_or_else(|| unread(&r.error, uri))?,
                // Rendu porté par les variantes : aucune playlist à lui.
                None => p.ok_or(OpenError::NotFound)?,
            };
            (p, Some(r))
        }
    })
}

// ------------------------------------------------------------------ média sans vidéo

/// Média d'une session de manifeste sans variante ouverte (choix laissé à l'utilisateur) : le
/// manifeste seul, sur `store` ; `cancel` est le jeton de la session, levé par `close`. Aucune
/// indexation (`index_end` vaut tout de suite `Ok`).
#[must_use]
pub fn manifest_media(
    manifest: &Arc<OttManifest>,
    store: Arc<Store>,
    cancel: Arc<AtomicBool>,
) -> Box<dyn MediaFile> {
    Box::new(OttOnly::new(
        store,
        OttMedia {
            manifest: Arc::clone(manifest),
            variant: None,
            table: None,
        },
        cancel,
    ))
}

/// Média OTT sans piste vidéo : manifeste seul, variante chiffrée (AES-128), rendu séparé ou
/// variante refusée. Aucune indexation : `index_end` vaut tout de suite `Ok`.
pub(crate) struct OttOnly {
    store: Arc<Store>,
    ott: OttMedia,
    /// Jeton de la session, levé par `close` (requêtes en cours de la session).
    cancel: Arc<AtomicBool>,
    closed: AtomicBool,
}

impl OttOnly {
    pub(crate) fn new(store: Arc<Store>, ott: OttMedia, cancel: Arc<AtomicBool>) -> OttOnly {
        OttOnly {
            store,
            ott,
            cancel,
            closed: AtomicBool::new(false),
        }
    }
}

impl MediaFile for OttOnly {
    fn format(&self) -> FormatKind {
        FormatKind::Other(match self.ott.manifest.format {
            OttFormat::Hls => HLS_READER,
            OttFormat::Dash => super::dash::DASH_READER,
        })
    }

    fn videos(&self) -> Vec<crate::VideoTrack> {
        Vec::new()
    }

    fn source(&self, _video: u32) -> Option<Arc<dyn ma_core::AuSource>> {
        None
    }

    fn progress(&self) -> Progress {
        Progress {
            bytes_done: 0,
            bytes_total: 0,
            complete: true,
        }
    }

    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        if self.closed.load(Ordering::SeqCst) {
            Err(OpenError::Abandoned)
        } else {
            Err(OpenError::NoVideo)
        }
    }

    fn alignment(&self, _video: u32, _pres_idx: u32) -> Result<Alignment, AlignError> {
        Err(AlignError::UnknownVideo)
    }

    fn store(&self) -> &Arc<Store> {
        &self.store
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.cancel.store(true, Ordering::SeqCst);
        self.store.discard();
    }

    fn frame_info(&self, _video: u32, _decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        Ok(None)
    }

    fn cancel_index(&self) {}

    fn index_end(&self) -> Option<Result<(), OpenError>> {
        Some(if self.closed.load(Ordering::SeqCst) {
            Err(OpenError::Abandoned)
        } else {
            Ok(())
        })
    }

    fn ott(&self) -> Option<&OttMedia> {
        Some(&self.ott)
    }
}

/// Positions des messages de playlist, par playlist (tests).
#[cfg(test)]
fn playlists_of(m: &OttManifest) -> std::collections::HashMap<String, usize> {
    let mut out = std::collections::HashMap::new();
    for p in &m.finding_playlists {
        *out.entry(p.clone()).or_insert(0) += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_playlists_with_or_without_bom() {
        assert!(is_hls(b"#EXTM3U\n#EXT-X-VERSION:3\n"));
        assert!(is_hls(b"\xEF\xBB\xBF#EXTM3U\r\n"));
        assert!(!is_hls(b"\x47\x00\x00"));
        assert!(!is_hls(b" #EXTM3U"));
    }

    #[test]
    fn video_variants_are_told_from_audio_ones() {
        let mut v = blank_variant(0, String::new());
        assert!(is_video(&v));
        v.codecs = Some("mp4a.40.2".into());
        assert!(!is_video(&v));
        for c in [
            "avc1.64001f,mp4a.40.2",
            "dvh1.05.06",
            "dva1.09.05",
            "dvav.09.05",
        ] {
            v.codecs = Some(c.into());
            assert!(is_video(&v), "{c}");
        }
        v.codecs = Some("mp4a.40.2".into());
        v.resolution = Some((640, 360));
        assert!(is_video(&v));
    }

    #[test]
    fn plan_shares_one_key_allocation() {
        let base = Url::parse("http://h/a/index.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n\
                    #EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\",KEYFORMAT=\"identity\"\n\
                    #EXTINF:2,\ns0.ts\n#EXTINF:2,\ns1.ts\n#EXTINF:2,\ns2.ts\n#EXT-X-ENDLIST\n";
        let (Playlist::Media(media), _) = ma_hls::parse(text, &base).unwrap() else {
            panic!("playlist média attendue");
        };
        let plan = plan_of(&media);
        let first = plan[0].key.as_ref().unwrap();
        assert!(
            plan.iter()
                .all(|p| Arc::ptr_eq(p.key.as_ref().unwrap(), first))
        );
    }

    #[test]
    fn media_only_findings_are_located_in_variant_zero() {
        let base = Url::parse("http://h/a/index.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.5,\nseg0.ts\n#EXT-X-ENDLIST\n";
        let (Playlist::Media(media), findings) = ma_hls::parse(text, &base).unwrap() else {
            panic!("playlist média attendue");
        };
        let m = media_only(&Location::Url(base.clone()), &base, media, findings);
        assert!(m.is_media_playlist());
        assert_eq!(m.variants.len(), 1);
        assert_eq!(m.variants[0].segments, 1);
        assert!(m.findings.is_empty() || playlists_of(&m).contains_key("variant:0"));
    }
}
