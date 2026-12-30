//! Sources OTT : résolveur réseau ([`NetResolver`]) et ressource segmentée
//! ([`SegmentedSource`], `ma_io::Source::Segmented`) avec sa table des segments
//! ([`SegmentTable`], `SEG.TABLE.01`).
//!
//! - **Ressource virtuelle** (`SEG.TABLE.02`) : les segments d'une variante, mis bout à bout dans
//!   l'ordre de la table, forment une suite d'octets que les lecteurs existants lisent comme un
//!   fichier. Chaque segment passe par une transformation ([`SegmentTransform`]), l'identité en
//!   M8 ([`Identity`]).
//! - **Dimensionnement** : à la construction, `NET_CONNECTIONS` requêtes en parallèle. Une plage
//!   (`EXT-X-BYTERANGE`) donne la taille sans requête ; sinon l'ouverture par le résolveur
//!   (`HEAD`) ; sinon, serveur sans `HEAD` ni lecture partielle, la lecture entière, mise en
//!   cache aussitôt (`NET.HTTP.02`). Un segment injoignable reste dans la table, `Missing`, sans
//!   octet virtuel, et le suivant est marqué discontinu (`SEG.MISSING.01`).
//! - **Lecture** : cache disque de l'espace de travail ([`ma_store::SegCache`], `SEG.TABLE.04`),
//!   puis le résolveur. Les octets virtuels ne bougent plus après la construction : un segment
//!   perdu à la lecture rend `IoError::Net`, puis [`ma_io::SourceImpl::resume_after`] le marque
//!   `Missing` et rend le début du suivant, ajouté aux discontinuités.
//! - **Annulation** (`NET.CANCEL.01`) : le jeton de la session est gardé par la source ; le
//!   dimensionnement, les lectures différées et l'anticipation l'observent par tranches de 50 ms.
//! - **Manifeste HLS** ([`open_manifest`], [`HlsReader`]) : maître et playlists médias lus une
//!   fois ; une variante s'ouvre depuis ce modèle ([`crate::Registry::open_variant`]).
//! - **Manifeste DASH** ([`open_dash_manifest`], [`DashReader`]) : MPD reconnu par son contenu,
//!   lu une fois dans le même modèle ([`OttManifest::dash`]), sans requête de segment.
//! - **Contrôle de fond d'un MPD** ([`DashControl`]) : index `sidx`, sondage des segments, durées
//!   et débit, équivalent DASH de [`ManifestControl`].
//! - **Événements** (`SEG.EVENT`) : balises d'événements de la playlist écrites dans la base à
//!   l'ouverture de la variante ; cohérence avec les sections SCTE-35 des segments contrôlée à la
//!   fin de son indexation (`control::coherence`).
//! - **Mémoire** : la table vit en mémoire, bornée par [`MAX_SEGMENTS`] (de l'ordre de 300 octets
//!   par ligne, URI comprise : environ 60 Mo à la borne).

mod capped;
mod control;
pub mod copy;
mod dash;
mod events;
mod head_probe;
mod hls;
mod listing;
mod manifest;
mod reconstruct;
mod segmented;
mod table;
mod whole_files;

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_io::{Cancel, EitherCancel, IoError, NetErrorKind, Source};
use ma_net::{HttpClient, HttpSource, MAX_UNRANGED_BYTES};
use url::Url;

pub use crate::messages::{
    DASH_BANDWIDTH_EXCEEDED, DASH_BANDWIDTH_MEASURED, DASH_BANDWIDTH_UNCHECKED,
    DASH_CONTROL_CAPPED, DASH_INDEX_NOT_KEPT, DASH_INIT_UNREACHABLE, DASH_REP_NOT_COPIED,
    DASH_SEGMENT_UNREACHABLE, HLS_AVERAGE_BANDWIDTH_OFF, HLS_AVERAGE_BANDWIDTH_PARTIAL,
    HLS_AVERAGE_BANDWIDTH_UNCHECKED, HLS_BANDWIDTH_EXCEEDED, HLS_CODECS_MISMATCH,
    HLS_CUE_WITHOUT_SCTE35, HLS_DURATION_MISMATCH, HLS_EVENTS_CAPPED, HLS_RECONSTRUCT_BYTERANGE,
    HLS_RECONSTRUCT_KEY_UNKNOWN, HLS_RECONSTRUCT_NO_PATTERN, HLS_RECONSTRUCTED,
    HLS_RESOLUTION_MISMATCH, HLS_SCTE35_NOT_DECLARED, HLS_SEGMENT_COUNT_MISMATCH,
    HLS_SEGMENT_MISALIGNED, HLS_SEGMENT_NOT_RAP, HLS_SEGMENT_UNREACHABLE, OPEN_COPY_TABLE,
    OTT_AUDIO_RENDITION_M9, OTT_ENCRYPTED_NO_DECODE, OTT_ENCRYPTED_NOT_INDEXED, OTT_LOCAL_COPY,
    OTT_LOCAL_COPY_LIVE, OTT_LOCAL_COPY_PARTIAL, OTT_MANIFEST_BUDGET, OTT_PLAN_OVERFLOW,
    OTT_SEGMENT_LOST, OTT_TOO_MANY_SEGMENTS,
};
pub use crate::registry::VariantInput;
pub use crate::registry::{LOCATION_UNSUPPORTED, LOCATION_VARIANT, VariantRef};
use crate::registry::{Location, RangeBody, ReadIf, Resolver, SizedHead, file_url_path};
pub use control::{
    AlignmentRowData, AlignmentTable, BANDWIDTH_MARGIN, ControlEvent, ControlOptions,
    DEFAULT_ALIGN_TOLERANCE_MS, MANIFEST_SUB_FAMILY, ManifestControl,
};
pub(crate) use control::{coherence, write_coherence};
pub(crate) use dash::InbandCheck;
pub use dash::{
    Container, DASH_READER, DashClock, DashControl, DashIndexes, DashModel, DashReader,
    DashSegments, IndexFindings, IndexState, MAX_SESSION_INDEX_BYTES, MAX_SHOWN_URI_BYTES,
    MAX_SIDX_BYTES, MAX_SIDX_DEPTH, MAX_SIDX_FETCHES, MatchRule, SHOWN_URI_TRUNCATED_BYTES,
    SIDX_SEARCH_BYTES, SidxError, SidxIndex, SidxSegment, SystemClock, dash_event_frame,
    indexed_segments, live_window, open_dash_manifest, open_dash_manifest_bytes,
    presentation_shifts, read_sidx_index, representation_chain, sniff_mpd, template_pattern,
};
pub use events::{EVENTS_SUB_FAMILY, MAX_MANIFEST_EVENTS};
pub use head_probe::{
    HEAD_PROBE_BYTES, HEAD_PROBE_FIRST, HeadProbe, InitInfo, NeedMore, init_info, probe_head,
    probe_head_fmp4,
};
pub use hls::{
    HLS_READER, HlsReader, MAX_MANIFEST_SEGMENTS, MAX_MANIFEST_TEXT_BYTES, MAX_MEDIA_PLAYLISTS,
    SEGMENTS_SUB_FAMILY, VARIANT_SUB_FAMILY, manifest_media, open_manifest,
};
pub(crate) use hls::{LostSegments, error_code, open_single_fmp4, open_variant, report};
pub use ma_dash::{
    AdaptationSet, AddressingKind, ContentKind, DashError, DateTime as MpdTime, EventStream,
    MAX_MPD_BYTES, Period as MpdPeriod, Pos as MpdPos, RepRef, SegmentInfoDecl, is_mpd,
};
pub use ma_hls::{ByteRange, RenditionKind};
pub use manifest::{Lacking, OttFormat, OttManifest, OttMedia, OttRendition, OttVariant};
pub use reconstruct::{
    Discovery, RECONSTRUCT_MAX, RECONSTRUCT_STOP_AFTER, Reconstructed, UriPattern, infer_pattern,
    reconstruct, reconstruct_variant,
};
pub use segmented::{Identity, SegmentTransform, SegmentedSource};
#[cfg(test)]
pub(crate) use table::Fixed;
pub(crate) use table::Piece;
pub use table::{
    DashSeg, InitPlan, InitRow, KeyInfo, SegmentMarks, SegmentOrigin, SegmentPlan, SegmentRow,
    SegmentState, SegmentTable,
};
pub use whole_files::WholeFiles;

/// Segments d'une variante au plus ; au-delà, refus typé ([`OTT_TOO_MANY_SEGMENTS`]).
pub const MAX_SEGMENTS: u32 = 200_000;

/// Requêtes simultanées pour le dimensionnement, la lecture des playlists, la reconstitution et
/// le contrôle (une seule constante).
pub const NET_CONNECTIONS: usize = 4;

/// Taille d'un segment au plus (celle d'une ressource lue d'un bloc, `ma_net`) : au-delà, le
/// segment est `Missing { TooLarge }` dès le dimensionnement, sans allocation.
pub const MAX_SEGMENT_BYTES: u64 = MAX_UNRANGED_BYTES;

/// Identifiant de `IoError::InvalidData` : plage d'un segment hors de ses octets (taille changée
/// par la transformation, ou au-delà de [`MAX_SEGMENT_BYTES`]).
pub const SEGMENT_BOUNDS: &str = "ott-segment-bounds";

/// Résolveur général d'une session : [`Location::File`] et URL `file://` par `files`, URL
/// `http(s)` par une [`HttpSource`] qui garde `cancel` ; [`Location::Variant`] et les autres
/// schémas sont refusés (`IoError::InvalidData`, [`LOCATION_VARIANT`],
/// [`LOCATION_UNSUPPORTED`]). Un résolveur par session : `cancel` est le jeton de la session,
/// levé par la fermeture et par le changement de variante.
///
/// **Règle d'origine** (décision 11) : un manifeste lu en HTTP(S) ne désigne que des ressources
/// HTTP(S) (segments, clés, `EXT-X-MAP`, playlists). Avec `local_files` faux (manifeste distant),
/// un fichier ou une URL `file://` est refusé sans être ouvert : `IoError::Net { kind: Refused }`.
pub struct NetResolver {
    client: Arc<HttpClient>,
    cancel: Arc<AtomicBool>,
    /// Observé par les requêtes : `cancel`, ou lui et l'arrêt de [`Resolver::stoppable`].
    stop: Arc<dyn Cancel>,
    /// Fichiers ([`Location::File`] et `file://`) : [`crate::FsResolver`], ou celui des tests.
    files: Arc<dyn Resolver>,
    /// Le manifeste de la session est local (fichier, partage monté) : fichiers permis.
    local_files: bool,
}

impl NetResolver {
    /// Résolveur d'une session dont le manifeste est **local** (fichier, partage monté) :
    /// fichiers, `file://` et HTTP(S) permis.
    #[must_use]
    pub fn local(
        client: Arc<HttpClient>,
        cancel: Arc<AtomicBool>,
        files: Arc<dyn Resolver>,
    ) -> NetResolver {
        NetResolver {
            client,
            stop: Arc::clone(&cancel) as _,
            cancel,
            files,
            local_files: true,
        }
    }

    /// Résolveur d'une session dont le manifeste est **distant** (HTTP(S)) : HTTP(S) seulement,
    /// tout fichier refusé sans être ouvert (décision 11).
    #[must_use]
    pub fn remote(
        client: Arc<HttpClient>,
        cancel: Arc<AtomicBool>,
        files: Arc<dyn Resolver>,
    ) -> NetResolver {
        NetResolver {
            client,
            stop: Arc::clone(&cancel) as _,
            cancel,
            files,
            local_files: false,
        }
    }

    /// Jeton d'annulation de la session.
    #[must_use]
    pub fn cancel(&self) -> &Arc<AtomicBool> {
        &self.cancel
    }
}

impl std::fmt::Debug for NetResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetResolver")
            .field("client", &self.client)
            .field("local_files", &self.local_files)
            .finish_non_exhaustive()
    }
}

/// Désignation vue par [`NetResolver`].
enum Target<'a> {
    File(Location),
    Http(&'a Url),
}

impl NetResolver {
    fn target<'a>(&self, loc: &'a Location) -> Result<Target<'a>, IoError> {
        let file = |loc: Location, shown: String| {
            if self.local_files {
                Ok(Target::File(loc))
            } else {
                Err(IoError::Net {
                    kind: NetErrorKind::Refused,
                    url: shown,
                })
            }
        };
        match loc {
            Location::File(p) => file(loc.clone(), p.display().to_string()),
            Location::Url(url) => match url.scheme() {
                "http" | "https" => Ok(Target::Http(url)),
                REFUSED_SCHEME => Err(IoError::Net {
                    kind: NetErrorKind::Refused,
                    url: url.path().to_string(),
                }),
                "file" => match file_url_path(url) {
                    Some(path) => file(Location::File(path), shown_url(url)),
                    None => Err(IoError::InvalidData(LOCATION_UNSUPPORTED)),
                },
                _ => Err(IoError::InvalidData(LOCATION_UNSUPPORTED)),
            },
            Location::Variant { .. } => Err(IoError::InvalidData(LOCATION_VARIANT)),
        }
    }
}

impl Resolver for NetResolver {
    fn stoppable(&self, stop: Arc<dyn Cancel>) -> Option<Arc<dyn Resolver>> {
        Some(Arc::new(NetResolver {
            client: Arc::clone(&self.client),
            cancel: Arc::clone(&self.cancel),
            stop: Arc::new(EitherCancel(Arc::clone(&self.stop), stop)),
            files: Arc::clone(&self.files),
            local_files: self.local_files,
        }))
    }

    fn allows_local_files(&self) -> bool {
        self.local_files
    }

    /// HTTP : `HEAD` ; refusé (400, 403, 405, 501), `GET` d'un octet (`Range: bytes=0-0`).
    /// 404 et 410 : absente. Un serveur qui ignore `Range` et répond par un corps de plus d'un
    /// octet prouve aussi la présence (refus `TooLarge` sans lire la suite).
    fn exists(&self, loc: &Location) -> Result<bool, IoError> {
        let url = match self.target(loc)? {
            Target::File(f) => return self.files.exists(&f),
            Target::Http(url) => url,
        };
        let absent = |k: &NetErrorKind| matches!(k, NetErrorKind::Status(404 | 410));
        match self.client.head(url, &self.stop) {
            Ok(_) => Ok(true),
            Err(e) if absent(&e.kind) => Ok(false),
            Err(e) if matches!(e.kind, NetErrorKind::Status(400 | 403 | 405 | 501)) => {
                match self.client.get_range_or_whole(url, 0..1, 1, &self.stop) {
                    Ok(_) => Ok(true),
                    Err(e) if e.kind == NetErrorKind::TooLarge => Ok(true),
                    Err(e) if absent(&e.kind) => Ok(false),
                    Err(e) => Err(e.into()),
                }
            }
            Err(e) => Err(e.into()),
        }
    }

    /// HTTP : `HEAD` (taille de `Content-Length`) ; refusé (400, 403, 405, 501), `GET` du premier
    /// octet, taille inconnue. Un serveur qui ignore `Range` et répond par un corps plus long
    /// prouve aussi la présence (refus `TooLarge` sans lire la suite).
    fn probe_size(&self, loc: &Location) -> Result<Option<u64>, IoError> {
        let url = match self.target(loc)? {
            Target::File(f) => return self.files.probe_size(&f),
            Target::Http(url) => url,
        };
        match self.client.head(url, &self.stop) {
            Ok(meta) => Ok(meta.len),
            Err(e) if matches!(e.kind, NetErrorKind::Status(400 | 403 | 405 | 501)) => {
                match self.client.get_range_or_whole(url, 0..1, 1, &self.stop) {
                    Ok(_) => Ok(None),
                    Err(e) if e.kind == NetErrorKind::TooLarge => Ok(None),
                    Err(e) => Err(e.into()),
                }
            }
            Err(e) => Err(e.into()),
        }
    }

    /// HTTP : un seul `GET Range` ; serveur qui ignore `Range` : les `range.end` premiers octets
    /// du corps sont lus, la suite abandonnée (une ressource plus longue n'est pas une erreur :
    /// ouverture par URL d'un TS servi sans lecture partielle), la plage en est extraite. Une
    /// plage qui finit au-delà de [`MAX_UNRANGED_BYTES`] reste refusée (`TooLarge`) sur un tel
    /// serveur : une plage lointaine ne fait pas lire toute la ressource.
    fn read_head(&self, loc: &Location, range: Range<u64>) -> Result<Vec<u8>, IoError> {
        if let Target::File(f) = self.target(loc)? {
            return self.files.read_head(&f, range);
        }
        self.read_sized(loc, range).map(|h| h.bytes)
    }

    /// HTTP : un seul `GET`, abandonné si `want` refuse la ressource ([`HttpClient::get_if`]).
    fn read_if(&self, loc: &Location, max: u64, want: ma_net::Want) -> Result<ReadIf, IoError> {
        let url = match self.target(loc)? {
            Target::File(f) => return self.files.read_if(&f, max, want),
            Target::Http(url) => url,
        };
        let (meta, bytes, whole) = self.client.get_if(url, max, want, &self.stop)?;
        Ok(ReadIf {
            bytes,
            whole,
            location: Some(meta.final_url),
        })
    }

    /// HTTP : la requête de [`Resolver::read_head`] ; taille de `Content-Range` (`206`), ou de
    /// `Content-Length` (`200`).
    fn read_sized(&self, loc: &Location, range: Range<u64>) -> Result<SizedHead, IoError> {
        let url = match self.target(loc)? {
            Target::File(f) => return self.files.read_sized(&f, range),
            Target::Http(url) => url,
        };
        if range.end.saturating_sub(range.start) > MAX_SEGMENT_BYTES {
            return Err(IoError::Net {
                kind: NetErrorKind::TooLarge,
                url: shown_url(url),
            });
        }
        let (meta, body, whole) = if range.end <= MAX_UNRANGED_BYTES {
            self.client
                .get_range_or_prefix_meta(url, range.clone(), &self.stop)?
        } else {
            self.client.get_range_or_whole_meta(
                url,
                range.clone(),
                MAX_UNRANGED_BYTES,
                &self.stop,
            )?
        };
        if !whole {
            return Ok(SizedHead {
                bytes: body,
                size: meta.total,
                ranged: true,
            });
        }
        let start = usize::try_from(range.start).unwrap_or(usize::MAX);
        let end = usize::try_from(range.end).unwrap_or(usize::MAX);
        Ok(SizedHead {
            bytes: body
                .get(start.min(body.len())..end.min(body.len()))
                .unwrap_or_default()
                .to_vec(),
            size: meta.len,
            ranged: false,
        })
    }

    /// HTTP : un seul `GET Range` ; serveur qui ignore `Range` : la ressource entière, au plus
    /// [`MAX_UNRANGED_BYTES`] octets (au-delà, `TooLarge` sans lire la suite).
    fn read_range(&self, loc: &Location, range: Range<u64>) -> Result<RangeBody, IoError> {
        let url = match self.target(loc)? {
            Target::File(f) => return self.files.read_range(&f, range),
            Target::Http(url) => url,
        };
        if range.end.saturating_sub(range.start) > MAX_SEGMENT_BYTES {
            return Err(IoError::Net {
                kind: NetErrorKind::TooLarge,
                url: shown_url(url),
            });
        }
        let (body, whole) =
            self.client
                .get_range_or_whole(url, range, MAX_UNRANGED_BYTES, &self.stop)?;
        Ok(if whole {
            RangeBody::Whole(body)
        } else {
            RangeBody::Range(body)
        })
    }

    /// HTTP : un seul `GET`, corps plafonné à `max` (au-delà, `TooLarge` sans lire la suite).
    fn read_capped(&self, loc: &Location, max: u64) -> Result<Vec<u8>, IoError> {
        match self.target(loc)? {
            Target::File(f) => self.files.read_capped(&f, max),
            Target::Http(url) => Ok(self.client.get(url, None, max, &self.stop)?),
        }
    }

    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        match self.target(loc)? {
            Target::File(f) => self.files.open(&f),
            Target::Http(url) => HttpSource::open(
                Arc::clone(&self.client),
                url.clone(),
                Arc::clone(&self.cancel),
            )
            .map(|s| Source::Http(Arc::new(s))),
        }
    }

    /// HTTP : une seule requête, sans `HEAD` (taille connue, manifeste figé) : `GET` simple
    /// plafonné à la taille pour une ressource entière, `GET Range` pour une plage ; serveur sans
    /// lecture partielle : `GET` entier (plafond [`MAX_UNRANGED_BYTES`]) dont la plage est
    /// extraite.
    fn read_known(
        &self,
        loc: &Location,
        range: Range<u64>,
        whole: bool,
    ) -> Result<Vec<u8>, IoError> {
        let url = match self.target(loc)? {
            Target::File(f) => return self.files.read_known(&f, range, whole),
            Target::Http(url) => url,
        };
        let len = range.end.saturating_sub(range.start);
        if len > MAX_SEGMENT_BYTES {
            return Err(IoError::Net {
                kind: NetErrorKind::TooLarge,
                url: shown_url(url),
            });
        }
        let body = if whole && range.start == 0 {
            self.client.get(url, None, len, &self.stop)?
        } else {
            // Serveur qui ignore `Range` (réponse `200`) : la ressource entière arrive dans la
            // même requête, la plage en est extraite. Un corps coupé ou un `Content-Range`
            // erroné restent des échecs.
            let (body, whole_body) = self.client.get_range_or_whole(
                url,
                range.clone(),
                MAX_UNRANGED_BYTES,
                &self.stop,
            )?;
            if whole_body {
                let start = usize::try_from(range.start).unwrap_or(usize::MAX);
                let end = usize::try_from(range.end).unwrap_or(usize::MAX);
                match body.get(start..end) {
                    Some(part) => part.to_vec(),
                    None => body
                        .get(start.min(body.len())..)
                        .unwrap_or_default()
                        .to_vec(),
                }
            } else {
                body
            }
        };
        if (body.len() as u64) < len {
            return Err(IoError::Truncated {
                expected_len: range.end,
                actual_len: range.start + body.len() as u64,
            });
        }
        Ok(body)
    }
}

/// Schéma d'une ressource refusée par la règle d'origine (décision 11) : URI non HTTP(S)
/// (`file://`…) citée par une playlist lue en HTTP(S). La désignation d'origine suit le `:` ;
/// [`NetResolver`] la refuse sans rien ouvrir (`net-refused`).
pub const REFUSED_SCHEME: &str = "x-ma-refused";

/// URI `u` d'une playlist, résolue contre l'emplacement de la playlist qui la cite, **règle
/// d'origine appliquée par playlist** (décision 11) : une playlist lue en HTTP(S) ne désigne que
/// des ressources HTTP(S), même sous un maître local ; autre schéma ⇒ URL
/// [`REFUSED_SCHEME`], jamais lue.
///
/// # Errors
/// Seulement si la résolution échoue, ce que la lecture de la playlist a déjà exclu.
pub fn cited(u: &ma_hls::Uri) -> Result<Url, url::ParseError> {
    Ok(confine_to(u.base(), u.url()?))
}

/// Règle d'origine (décision 11), seule écriture de la règle pour HLS ([`cited`]) et DASH
/// (`DashModel::confine`) : une ressource désignée depuis `base` en HTTP(S) est HTTP(S) ; toute
/// autre URL devient une URL [`REFUSED_SCHEME`] qui garde sa désignation, jamais lue.
///
/// Jamais de panique (S22-1) : une URL déjà refusée est rendue telle quelle ; sinon sa
/// désignation (`schéma:…`, jamais `/` en tête) donne un chemin opaque ; à défaut, l'URL
/// constante [`REFUSED_INVALID`].
#[must_use]
pub(crate) fn confine_to(base: &Url, url: Url) -> Url {
    let web = |x: &Url| matches!(x.scheme(), "http" | "https");
    if !web(base) || web(&url) || url.scheme() == REFUSED_SCHEME {
        return url;
    }
    Url::parse(&format!("{REFUSED_SCHEME}:{}", url.as_str()))
        .ok()
        .filter(|u| u.scheme() == REFUSED_SCHEME)
        .unwrap_or_else(|| REFUSED_INVALID_URL.clone())
}

/// Désignation d'une ressource refusée dont l'URL d'origine ne se garde pas.
pub const REFUSED_INVALID: &str = "x-ma-refused:invalid";

static REFUSED_INVALID_URL: std::sync::LazyLock<Url> = std::sync::LazyLock::new(|| {
    // Constante vérifiée par `refused_invalid_parses`.
    Url::parse(REFUSED_INVALID).unwrap_or_else(|_| unreachable!("constante"))
});

/// URL telle que montrée (table, erreurs, messages) : entière, identifiants (`user:pass@`) et
/// chaîne de requête compris, l'outil servant au diagnostic (décision du porteur du
/// 2026-12-22).
#[must_use]
pub fn shown_url(url: &url::Url) -> String {
    // Ressource refusée par la règle d'origine : sa désignation d'origine, jamais le schéma
    // interne.
    if url.scheme() == REFUSED_SCHEME {
        return url.path().to_string();
    }
    url.as_str().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_invalid_parses() {
        assert_eq!(REFUSED_INVALID_URL.scheme(), REFUSED_SCHEME);
        assert_eq!(shown_url(&REFUSED_INVALID_URL), "invalid");
    }

    /// S22-1 : aucune entrée ne fait paniquer la règle d'origine.
    #[test]
    fn confine_never_panics() {
        let base = Url::parse("http://h/a/m").unwrap();
        for u in [
            "x-ma-refused://h//[bad/",
            "file:///etc/passwd",
            "x-other://h//[bad",
            "data:,x",
        ] {
            let c = confine_to(&base, Url::parse(u).unwrap());
            assert_eq!(c.scheme(), REFUSED_SCHEME, "{u}");
        }
        let local = Url::parse("file:///m.mpd").unwrap();
        let f = Url::parse("file:///etc/x").unwrap();
        assert_eq!(confine_to(&local, f.clone()), f);
    }
}
