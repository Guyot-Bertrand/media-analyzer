//! Registre de formats (spec M2b §3.3) : détection par le **contenu** (jamais par l'extension)
//! et aiguillage vers un lecteur ([`FormatReader`]) qui rend un [`MediaFile`].
//!
//! Rien ici ne suppose qu'un média est un fichier local unique ni du TS : une ressource est
//! désignée par une [`Location`] et ouverte par un [`Resolver`], que le lecteur reçoit
//! ([`Input::resolver`]) pour ouvrir d'autres ressources (segments d'une playlist en M8) ; le
//! format détecté ([`FormatKind`]) est extensible (`#[non_exhaustive]`, [`FormatKind::Other`]).
//!
//! Ordre d'une ouverture ([`Registry::open`]) : [`Registry::probe`] (ouverture, tête, détection ;
//! aucune base), puis création de la base de travail, puis [`Registry::open_probed`]. Une base
//! n'existe donc qu'après une détection réussie, et elle est supprimée si le lecteur échoue.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_core::{
    Alignment, AuSource, Codec, DependsOn, FrameEntry, Integrity, Progress, StampSource,
};
use ma_es::ParamSet;
use ma_io::{Cancel, FileSource, HeadError, IoError, PROBE_BYTES, ReadAt, Source, read_head};
use ma_store::{SegCache, Store, StoreError, StoreOptions, Workspace};
use ma_tr101290::{AnalysisOptions, AnalyzeError, Launch, TrConfigError, TransportAnalysis};
use ma_ts::{PacketFormat, TsStructure, detect_format};

use crate::bmff::{BmffKind, BmffReader, InitMismatch, check_init, fragment_tracks};
use crate::buffers::BuffersAnalysis;
use crate::check::{SyntaxAnalysis, copy_io, copy_store};
use crate::messages::{
    MP4_INIT_INCOMPATIBLE, OPEN_ABANDONED, OPEN_ACCESS_DENIED, OPEN_ANALYSIS_SETTINGS,
    OPEN_COPY_TABLE, OPEN_EMPTY, OPEN_IO, OPEN_NO_VIDEO, OPEN_NOT_COPIED, OPEN_NOT_FOUND,
    OPEN_UNRECOGNIZED, OPEN_WORKSPACE,
};
use crate::ott::copy::open::LocalCopy;
use crate::ott::copy::table::TableFault;
use crate::ott::{DashReader, HlsReader, OttManifest, OttMedia};
use crate::readers::{EsReader, RAW_ES_READER, TS_READER, TsReader};
use crate::syntax::SyntaxAccess;
use crate::timing::TimingAnalysis;

/// Lancement par défaut du contrôle de syntaxe vidéo : à la demande ([`SyntaxAnalysis::check`]).
/// Fixé par la mesure de la Tâche 17 de M4 (règle des 10 %, `docs/10-mesures-m4.md` §1) : le
/// contrôle complet greffé sur l'indexation la ralentit de 12,0 % sur `uhd_big` (4,7 % sur
/// `mpts_long`). L'indexation lit alors la syntaxe en `SyntaxLevel::IndexOnly` (jeux de
/// paramètres en base, aucun message) ; `Launch::WithIndex` reste disponible par
/// `Registry::mvp_opts`. Les constructeurs de bas niveau (`SyntaxLevel::default`,
/// `IndexOptions::default`, `TsFile::start`, `EsFile::start`) restent en `SyntaxLevel::Full` : un
/// appelant qui contourne le registre choisit son niveau explicitement.
pub const DEFAULT_SYNTAX_LAUNCH: Launch = Launch::OnDemand;

/// Enveloppe du lecteur donné aux passes de fond (réanalyse de transport, contrôle de syntaxe) :
/// reçoit le lecteur direct du fichier, rend celui que les passes liront (barrière de
/// `ma-engine`, qui fait céder les analyses à la navigation).
pub type BackgroundReader = Arc<dyn Fn(Arc<dyn ReadAt>) -> Arc<dyn ReadAt> + Send + Sync>;

/// Réglages d'ouverture des lecteurs du MVP : analyse de transport (TS), lancement du contrôle
/// de syntaxe vidéo (`WithIndex` : indexation en `SyntaxLevel::Full`, messages dans l'analyse
/// `Syntax` ouverte au lancement ; `OnDemand` : indexation en `IndexOnly`, aucun message de
/// syntaxe avant [`SyntaxAnalysis::check`]) et enveloppe du lecteur des passes de fond (`None` :
/// lecteur direct ; l'indexation, elle, n'est jamais enveloppée).
#[derive(Clone)]
pub struct OpenOptions {
    pub analysis: AnalysisOptions,
    pub syntax: Launch,
    /// Enveloppe du lecteur donné aux passes de fond (barrière de `ma-engine`).
    pub background_reader: Option<BackgroundReader>,
    /// Contrôles MP4 déclaré/mesuré (M8c).
    pub declared: crate::DeclaredOptions,
}

impl std::fmt::Debug for OpenOptions {
    /// `background_reader` montré `Some(..)` ou `None` (une fermeture n'est pas `Debug`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenOptions")
            .field("analysis", &self.analysis)
            .field("syntax", &self.syntax)
            .field(
                "background_reader",
                &wrap_name(self.background_reader.as_ref()),
            )
            .field("declared", &self.declared)
            .finish()
    }
}

/// Valeur `Debug` écrite `..` (fermeture d'une enveloppe de lecteur).
pub(crate) struct Elided;

impl std::fmt::Debug for Elided {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("..")
    }
}

/// Forme `Debug` d'une enveloppe de lecteur : `Some(..)` ou `None`.
pub(crate) fn wrap_name(w: Option<&BackgroundReader>) -> Option<Elided> {
    w.map(|_| Elided)
}

impl Default for OpenOptions {
    /// `AnalysisOptions::default()`, [`DEFAULT_SYNTAX_LAUNCH`], aucune enveloppe.
    fn default() -> OpenOptions {
        OpenOptions {
            analysis: AnalysisOptions::default(),
            syntax: DEFAULT_SYNTAX_LAUNCH,
            background_reader: None,
            declared: crate::DeclaredOptions::default(),
        }
    }
}

/// Format imposé par l'appelant au lieu de la détection ([`Registry::probe_as`],
/// [`crate::Opener::start_as`]) ; nommé ainsi pour ne pas se confondre avec
/// `ma_engine::api::FormatChoice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ForcedFormat {
    /// Flux de transport : la tête doit en être un (`ma_ts::detect_format`).
    Ts,
    /// Flux élémentaire vidéo brut du codec donné, pris sans détection.
    RawEs(Codec),
}

/// Désignation d'une ressource à ouvrir : fichier, URL (`http`, `https`, `file`), ou variante
/// d'un manifeste.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    /// Fichier local (ou monté).
    File(PathBuf),
    /// Ressource désignée par une URL : HTTP(S) ([`crate::ott::NetResolver`]) ou `file://`.
    Url(url::Url),
    /// Variante ou rendu d'un manifeste. Ce n'est qu'un identifiant (titre, journal) : une
    /// variante ne s'ouvre jamais en relisant sa playlist, mais depuis le manifeste déjà lu
    /// (Tâche 11) ; un résolveur la refuse ([`LOCATION_VARIANT`]).
    Variant {
        manifest: Box<Location>,
        variant: VariantRef,
    },
}

/// Variante (`EXT-X-STREAM-INF`, rang) ou rendu (`EXT-X-MEDIA`, rang) d'un manifeste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VariantRef {
    Variant(u32),
    Rendition(u32),
}

/// Identifiant de `IoError::InvalidData` : un résolveur n'ouvre pas une variante
/// ([`Location::Variant`]).
pub const LOCATION_VARIANT: &str = "ma-location-variant";
/// Identifiant de `IoError::InvalidData` : désignation que le résolveur ne sait pas ouvrir
/// (schéma d'URL, ou HTTP pour [`FsResolver`]).
pub const LOCATION_UNSUPPORTED: &str = "ma-location-unsupported";

/// Ouvre une ressource désignée par une [`Location`] et rend une [`Source`] (un fichier, une
/// ressource HTTP…, `#[non_exhaustive]`). Le registre ne lit jamais le système de fichiers
/// lui-même : un lecteur ouvre aussi par lui les ressources qu'un média désigne.
pub trait Resolver: Send + Sync {
    /// # Errors
    /// Celle de l'ouverture (`PermissionDenied` pour un refus d'accès, `NotFound` pour une
    /// ressource absente) ; `InvalidData` ([`LOCATION_VARIANT`], [`LOCATION_UNSUPPORTED`]) pour
    /// une désignation refusée.
    fn open(&self, loc: &Location) -> Result<Source, IoError>;

    /// Le résolveur ouvre les fichiers locaux (`Location::File`, `file://`). Faux : tout
    /// fichier est refusé, et rien ne doit sonder le système de fichiers pour lui (manifeste
    /// distant, [`crate::ott::NetResolver::remote`]). Défaut `true`.
    fn allows_local_files(&self) -> bool {
        true
    }

    /// Copie locale dont ce résolveur lit les fichiers : ses adresses sont celles du serveur, mais le
    /// contenu est local ([`crate::ott::copy::open::CopyResolver`]). Une enveloppe la transmet.
    /// Défaut `None`.
    fn local_copy(&self) -> Option<&Arc<LocalCopy>> {
        None
    }

    /// Le même résolveur, dont les requêtes s'arrêtent aussi quand `stop` est levé. Défaut `None` :
    /// ses lectures vont au bout.
    fn stoppable(&self, stop: Arc<dyn Cancel>) -> Option<Arc<dyn Resolver>> {
        let _ = stop;
        None
    }

    /// Lit les octets `range` de `loc`, ressource dont la taille est déjà connue (`whole` : la
    /// plage couvre toute la ressource). Une ressource HTTP se lit alors en une seule requête,
    /// sans `HEAD` ([`crate::ott::NetResolver`]). Défaut : [`Resolver::open`], puis lectures
    /// positionnelles. Au-delà de [`crate::ott::MAX_SEGMENT_BYTES`] : refus sans allocation.
    ///
    /// # Errors
    /// Celle de l'ouverture ou de la lecture ; `Truncated` si la ressource est plus courte.
    fn read_known(
        &self,
        loc: &Location,
        range: std::ops::Range<u64>,
        whole: bool,
    ) -> Result<Vec<u8>, IoError> {
        let _ = whole;
        let src = self.open(loc)?;
        read_range(&src, range)
    }

    /// La ressource `loc` existe (sondage de la reconstitution, `HLS.RECON.03`) : HTTP par
    /// `HEAD`, repli sur un `GET` d'un octet ([`crate::ott::NetResolver`]). Défaut : ouverture
    /// par [`Resolver::open`] ; une ressource absente (`NotFound`, statut 404 ou 410) vaut
    /// `false`.
    ///
    /// # Errors
    /// Tout autre échec de l'ouverture (annulation comprise).
    fn exists(&self, loc: &Location) -> Result<bool, IoError> {
        match self.open(loc) {
            Ok(_) => Ok(true),
            Err(e) if is_absent(&e) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Ressource `loc` lue entière, au plus `max` octets (page d'index d'un dossier HTTP,
    /// `HLS.RECON.02`) ; au-delà, `IoError::Net { kind: TooLarge }` sans lire la suite. Défaut :
    /// [`Resolver::open`], taille comparée, puis lecture.
    ///
    /// # Errors
    /// Celles de l'ouverture et de la lecture ; `TooLarge` au-delà de `max`.
    fn read_capped(&self, loc: &Location, max: u64) -> Result<Vec<u8>, IoError> {
        let src = self.open(loc)?;
        let len = src.len();
        if len > max || len > crate::ott::MAX_SEGMENT_BYTES {
            return Err(IoError::Net {
                kind: ma_io::NetErrorKind::TooLarge,
                url: shown(loc),
            });
        }
        read_range(&src, 0..len)
    }

    /// Sondage d'un segment par le contrôle des manifestes (`HLS.CHECK.06`) : la ressource
    /// répond, et sa taille si elle est annoncée. HTTP : `HEAD` ; refusé (400, 403, 405, 501),
    /// `GET` du premier octet (`Range: bytes=0-0`), taille inconnue
    /// ([`crate::ott::NetResolver`]). Défaut : [`Resolver::open`] et sa longueur.
    ///
    /// # Errors
    /// Celle de la requête ou de l'ouverture (statut, délai, annulation…).
    fn probe_size(&self, loc: &Location) -> Result<Option<u64>, IoError> {
        self.open(loc).map(|s| Some(s.len()))
    }

    /// Octets `range` du début d'une ressource, au plus `range.end - range.start` (moins si la
    /// ressource est plus courte), lus pour la tête d'un segment (contrôle des manifestes). HTTP :
    /// un seul `GET Range` ; un serveur qui ignore `Range` n'est lu entier que si la ressource
    /// tient dans `range.end` octets, sinon `TooLarge` sans lire la suite. Défaut :
    /// [`Resolver::open`], puis lecture positionnelle bornée à la longueur.
    ///
    /// # Errors
    /// Celle de la requête, de l'ouverture ou de la lecture.
    fn read_head(&self, loc: &Location, range: std::ops::Range<u64>) -> Result<Vec<u8>, IoError> {
        let src = self.open(loc)?;
        let end = range.end.min(src.len());
        if range.start >= end {
            return Ok(Vec::new());
        }
        read_range(&src, range.start..end)
    }

    /// Ressource lue entière si son début convient à `want` ([`ma_net::Want`] : `None`, à revoir avec
    /// plus d'octets ; `Some(false)`, lecture abandonnée). HTTP : **une seule requête**
    /// ([`crate::ott::NetResolver`]). Défaut : [`Resolver::open`], puis lectures positionnelles.
    ///
    /// # Errors
    /// Celle de la requête, de l'ouverture ou de la lecture ; `TooLarge` pour une ressource voulue,
    /// ou jamais jugée, de plus de `max` octets.
    fn read_if(&self, loc: &Location, max: u64, want: ma_net::Want) -> Result<ReadIf, IoError> {
        let src = self.open(loc)?;
        let len = src.len();
        let mut n = 64;
        loop {
            let bytes = read_range(&src, 0..len.min(n).min(max))?;
            let end = bytes.len() as u64 == len.min(max);
            let whole = match want(&bytes) {
                Some(false) => false,
                None if !end => {
                    n = n.saturating_mul(2);
                    continue;
                }
                _ if len > max => {
                    return Err(IoError::Net {
                        kind: ma_io::NetErrorKind::TooLarge,
                        url: shown(loc),
                    });
                }
                _ => true,
            };
            return Ok(ReadIf {
                bytes: if whole && !end {
                    read_range(&src, 0..len)?
                } else {
                    bytes
                },
                whole,
                location: src.final_location().and_then(|u| url::Url::parse(&u).ok()),
            });
        }
    }

    /// Octets `range` de `loc` (moins si la ressource finit avant), en une seule requête, en
    /// disant si le serveur a envoyé la ressource entière : l'appelant qui lit plusieurs plages
    /// garde alors ce corps ([`crate::ott::NetResolver`]). Défaut : [`Resolver::read_head`].
    ///
    /// # Errors
    /// Celle de la requête, de l'ouverture ou de la lecture ; HTTP : `Status(416)` pour une plage
    /// qui commence après la fin.
    fn read_range(
        &self,
        loc: &Location,
        range: std::ops::Range<u64>,
    ) -> Result<RangeBody, IoError> {
        self.read_head(loc, range).map(RangeBody::Range)
    }

    /// [`Resolver::read_head`] qui rend aussi la taille de la ressource, sans autre requête : la
    /// lecture de la tête d'un segment tient lieu de sondage. Défaut : [`Resolver::open`], puis
    /// lecture positionnelle bornée à la longueur.
    ///
    /// # Errors
    /// Comme [`Resolver::read_head`] ; HTTP : `Status(416)` pour une ressource vide.
    fn read_sized(
        &self,
        loc: &Location,
        range: std::ops::Range<u64>,
    ) -> Result<SizedHead, IoError> {
        let src = self.open(loc)?;
        let size = src.len();
        let end = range.end.min(size);
        let bytes = if range.start < end {
            read_range(&src, range.start..end)?
        } else {
            Vec::new()
        };
        Ok(SizedHead {
            bytes,
            size: Some(size),
            ranged: true,
        })
    }
}

/// `loc` montré dans une erreur.
fn shown(loc: &Location) -> String {
    match loc {
        Location::File(p) => p.display().to_string(),
        Location::Url(u) => crate::ott::shown_url(u),
        Location::Variant { .. } => String::new(),
    }
}

/// Ce que rend [`Resolver::read_if`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadIf {
    pub bytes: Vec<u8>,
    /// `bytes` est la ressource entière ; faux : son début, refusé.
    pub whole: bool,
    /// Emplacement après redirection, si la ressource en a un.
    pub location: Option<url::Url>,
}

/// Octets rendus par [`Resolver::read_sized`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizedHead {
    pub bytes: Vec<u8>,
    /// Taille entière de la ressource, si la réponse la donne (HTTP : `Content-Range`, ou
    /// `Content-Length` d'un serveur sans `Range`).
    pub size: Option<u64>,
    /// Faux : le serveur ignore `Range` (une plage lointaine fait lire tout ce qui la précède).
    pub ranged: bool,
}

/// Octets rendus par [`Resolver::read_range`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeBody {
    /// La plage demandée, plus courte si la ressource finit avant.
    Range(Vec<u8>),
    /// La ressource entière : le serveur ignore `Range`. À garder plutôt qu'à redemander.
    Whole(Vec<u8>),
}

/// Échec d'ouverture qui dit que la ressource n'existe pas : fichier absent, statut 404 ou 410.
pub(crate) fn is_absent(e: &IoError) -> bool {
    match e {
        IoError::Os(os) => os.kind() == std::io::ErrorKind::NotFound,
        IoError::Net {
            kind: ma_io::NetErrorKind::Status(404 | 410),
            ..
        } => true,
        _ => false,
    }
}

/// Lit la plage `range` de `src` (au plus [`crate::ott::MAX_SEGMENT_BYTES`] octets).
pub(crate) fn read_range(
    src: &dyn ReadAt,
    range: std::ops::Range<u64>,
) -> Result<Vec<u8>, IoError> {
    let len = range.end.saturating_sub(range.start);
    if len > crate::ott::MAX_SEGMENT_BYTES {
        return Err(IoError::InvalidData(crate::ott::SEGMENT_BOUNDS));
    }
    let n = usize::try_from(len).map_err(|_| IoError::InvalidData(crate::ott::SEGMENT_BOUNDS))?;
    let mut buf = vec![0u8; n];
    let mut done = 0;
    while done < n {
        let got = src.read_at(range.start + done as u64, &mut buf[done..])?;
        if got == 0 {
            return Err(IoError::Truncated {
                expected_len: range.end,
                actual_len: range.start + done as u64,
            });
        }
        done += got;
    }
    Ok(buf)
}

/// Chemin local d'une URL `file://` (`None` : autre schéma, ou URL sans chemin local).
pub(crate) fn file_url_path(url: &url::Url) -> Option<PathBuf> {
    if url.scheme() == "file" {
        url.to_file_path().ok()
    } else {
        None
    }
}

/// [`Resolver`] du système de fichiers local ([`FileSource::open`]) : [`Location::File`] et URL
/// `file://` ; le reste est refusé (`InvalidData`). Le résolveur général, réseau compris, est
/// [`crate::ott::NetResolver`].
#[derive(Debug, Clone, Copy, Default)]
pub struct FsResolver;

impl Resolver for FsResolver {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        match loc {
            Location::File(path) => FileSource::open(path).map(Source::File),
            Location::Url(url) => match file_url_path(url) {
                Some(path) => FileSource::open(&path).map(Source::File),
                None => Err(IoError::InvalidData(LOCATION_UNSUPPORTED)),
            },
            Location::Variant { .. } => Err(IoError::InvalidData(LOCATION_VARIANT)),
        }
    }
}

/// Ressource ouverte et sa tête (au plus [`PROBE_BYTES`] octets), remise au lecteur avec le
/// [`Resolver`] qui l'a ouverte.
pub struct Input {
    pub location: Location,
    pub source: Source,
    pub head: Vec<u8>,
    pub resolver: Arc<dyn Resolver>,
    /// Espace de travail de l'ouverture, posé par [`Registry::open`] (et par l'ouverture hors
    /// du fil appelant, [`crate::Opener`]) : lu par le lecteur TS (borne de l'espace,
    /// `Workspace::over_budget`) et par le lecteur HLS (cache des segments d'une variante
    /// ouverte d'office). `None` : ni borne surveillée, ni analyse d'office.
    pub workspace: Option<Arc<Workspace>>,
}

/// Ce qu'il faut pour ouvrir une variante ([`Registry::open_variant`]) : résolveur, cache des
/// segments et jeton d'annulation de la session (levé par la fermeture et par le changement de
/// variante), espace de travail (borne surveillée pendant l'indexation).
pub struct VariantInput {
    pub resolver: Arc<dyn Resolver>,
    pub cache: Arc<SegCache>,
    pub cancel: Arc<AtomicBool>,
    pub workspace: Arc<Workspace>,
    /// Segments reconstitués de la variante ([`crate::ott::reconstruct_variant`], tenus par
    /// l'état de manifeste du moteur) : la table devient `before`, les segments listés, puis
    /// `after`. `None` : segments listés seuls.
    pub reconstructed: Option<Arc<crate::ott::Reconstructed>>,
    /// DASH : index des `SegmentBase` déjà lus par le contrôle de fond et fichiers entiers des
    /// serveurs sans `Range`, **un par session**. `None` : propres à cette ouverture (et HLS).
    pub dash_indexes: Option<Arc<crate::ott::DashIndexes>>,
}

impl std::fmt::Debug for VariantInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VariantInput")
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Input")
            .field("location", &self.location)
            .field("head", &self.head.len())
            .finish_non_exhaustive()
    }
}

impl Input {
    /// Ouvre `loc` par `resolver` et lit sa tête : seule lecture de tête de `ma-open` (C27),
    /// par la règle commune `ma_io::read_head` (aussi celle de `ma_ts::probe`). Ne crée aucune
    /// base.
    ///
    /// # Errors
    /// `AccessDenied` (lecture refusée), `NotFound`, `Empty` (taille nulle), `Io`.
    pub fn open(loc: Location, resolver: Arc<dyn Resolver>) -> Result<Input, OpenError> {
        let source = resolver.open(&loc).map_err(HeadError::from)?;
        let head = read_head(&source, PROBE_BYTES)?;
        Ok(Input {
            location: loc,
            source,
            head,
            resolver,
            workspace: None,
        })
    }
}

/// Format détecté par un lecteur. M8 ajoute ses variantes sans casser les `match` des
/// appelants (`#[non_exhaustive]`) ; un lecteur hors du moteur se nomme par [`FormatKind::Other`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatKind {
    /// Flux de transport MPEG-2 : format des paquets et offset du premier octet 0x47.
    Ts { format: PacketFormat, start: u64 },
    /// Flux élémentaire vidéo brut (STRUCT.OPEN.03).
    RawEs(Codec),
    /// Fichier ISO BMFF (MP4, MOV, MP4 fragmenté, fragment seul ; MP4.OPEN.01).
    Bmff(BmffKind),
    /// Format d'un autre lecteur, nommé par lui.
    Other(&'static str),
}

/// Nature de la racine de l'arbre d'un média, côté moteur (C30) : le libellé affiché
/// (« Fichier ES brut »…) est rendu par l'interface (M6).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootKind {
    TransportStream {
        format: PacketFormat,
    },
    /// « Fichier ES brut » avec le codec détecté (STRUCT.OPEN.03).
    RawEs {
        codec: Codec,
    },
    /// Fichier MP4, MOV, MP4 fragmenté ou fragment seul.
    Bmff {
        kind: BmffKind,
    },
    Other(&'static str),
}

impl FormatKind {
    /// Nature de la racine de l'arbre de ce format.
    #[must_use]
    pub fn root(&self) -> RootKind {
        match *self {
            FormatKind::Ts { format, .. } => RootKind::TransportStream { format },
            FormatKind::RawEs(codec) => RootKind::RawEs { codec },
            FormatKind::Bmff(kind) => RootKind::Bmff { kind },
            FormatKind::Other(name) => RootKind::Other(name),
        }
    }
}

/// Piste vidéo d'un média : PID d'un TS, ou [`crate::ES_TRACK`] pour un ES brut (M8 : `track_ID`
/// MP4, sur 32 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VideoTrack {
    pub id: u32,
    pub codec: Codec,
    /// Numéro du programme (TS) ; `None` hors programme ou sans programme (ES brut).
    pub program: Option<u16>,
}

/// Échec d'une ouverture. Le moteur n'émet aucun texte : [`OpenError::message_id`] donne
/// l'identifiant Fluent du message à montrer (STRUCT.OPEN.04).
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("ressource vide")]
    Empty,
    #[error("accès refusé")]
    AccessDenied,
    /// Ressource absente.
    #[error("ressource absente")]
    NotFound,
    /// Variante, rendu ou Representation absent d'une copie locale (`NET.DL.02`, `NET.DL.03`) :
    /// pas choisi à la copie, ou aucun de ses fichiers reçu.
    #[error("absent de la copie locale")]
    NotCopied,
    /// Copie locale refusée par sa table, ou dont un manifeste reçu n'est plus le même.
    #[error("table de la copie locale : {0:?}")]
    CopyTable(TableFault),
    #[error("format non reconnu")]
    Unrecognized,
    #[error("aucune vidéo")]
    NoVideo,
    #[error(transparent)]
    Io(IoError),
    /// Base de travail indisponible (dossier, création, écrivain arrêté sur erreur).
    #[error("base de travail : {0}")]
    Workspace(StoreError),
    /// Média fermé ([`MediaFile::close`]) ou base supprimée pendant l'ouverture.
    #[error("ouverture abandonnée")]
    Abandoned,
    /// Réglages de l'analyse de transport refusés (`TrConfig::validate`).
    #[error("réglages d'analyse : {0}")]
    AnalysisSettings(TrConfigError),
    /// Indexation arrêtée par la borne de l'espace de travail (`WORK.MAX.01`, message
    /// `store-workspace-full` au rapport) : un arrêt comme une annulation, résultats partiels
    /// gardés, jamais un échec. Rendue seulement par [`MediaFile::index_end`].
    #[error("indexation arrêtée : espace de travail plein")]
    WorkspaceFull,
    /// Segment d'initialisation désigné pour un fragment seul refusé
    /// ([`Registry::open_with_init`], MP4.FRAG.01) : rien n'est ouvert.
    #[error("segment d'initialisation incompatible : {0:?}")]
    InitIncompatible(InitMismatch),
    /// MPD refusé par sa lecture (`ma_dash::parse`) : encodage, XML mal formé, racine autre que
    /// `MPD`, `DOCTYPE`, borne dépassée ; message de [`ma_dash::DashError::id`] (paramètres
    /// `root`, `limit`).
    #[error("MPD refusé : {0}")]
    Dash(ma_dash::DashError),
}

impl OpenError {
    /// Copie (les erreurs d'E/S et de base ne sont pas `Clone`), règle de
    /// `CheckError::reissue` : genre et texte gardés.
    pub(crate) fn reissue(&self) -> OpenError {
        match self {
            OpenError::Empty => OpenError::Empty,
            OpenError::AccessDenied => OpenError::AccessDenied,
            OpenError::NotFound => OpenError::NotFound,
            OpenError::NotCopied => OpenError::NotCopied,
            OpenError::CopyTable(f) => OpenError::CopyTable(*f),
            OpenError::Unrecognized => OpenError::Unrecognized,
            OpenError::NoVideo => OpenError::NoVideo,
            OpenError::Io(e) => OpenError::Io(copy_io(e)),
            OpenError::Workspace(e) => OpenError::Workspace(copy_store(e)),
            OpenError::Abandoned => OpenError::Abandoned,
            OpenError::AnalysisSettings(e) => OpenError::AnalysisSettings(*e),
            OpenError::WorkspaceFull => OpenError::WorkspaceFull,
            OpenError::InitIncompatible(m) => OpenError::InitIncompatible(m.clone()),
            OpenError::Dash(e) => OpenError::Dash(e.clone()),
        }
    }

    /// Identifiant Fluent du message (présent dans `locales/{fr,en}/engine.ftl`).
    #[must_use]
    pub fn message_id(&self) -> &'static str {
        match self {
            OpenError::Empty => OPEN_EMPTY.id,
            OpenError::AccessDenied => OPEN_ACCESS_DENIED.id,
            OpenError::NotFound => OPEN_NOT_FOUND.id,
            OpenError::NotCopied => OPEN_NOT_COPIED.id,
            OpenError::CopyTable(_) => OPEN_COPY_TABLE.id,
            OpenError::Unrecognized => OPEN_UNRECOGNIZED.id,
            OpenError::NoVideo => OPEN_NO_VIDEO.id,
            OpenError::Io(_) => OPEN_IO.id,
            OpenError::Workspace(_) => OPEN_WORKSPACE.id,
            OpenError::Abandoned => OPEN_ABANDONED.id,
            OpenError::AnalysisSettings(_) => OPEN_ANALYSIS_SETTINGS.id,
            OpenError::WorkspaceFull => ma_store::WORKSPACE_FULL.id,
            OpenError::InitIncompatible(_) => MP4_INIT_INCOMPATIBLE.id,
            OpenError::Dash(e) => e.id(),
        }
    }
}

impl From<HeadError> for OpenError {
    fn from(e: HeadError) -> OpenError {
        match e {
            HeadError::Empty => OpenError::Empty,
            HeadError::AccessDenied => OpenError::AccessDenied,
            HeadError::NotFound => OpenError::NotFound,
            HeadError::Io(e) => OpenError::Io(e),
        }
    }
}

impl From<AnalyzeError> for OpenError {
    /// Réglages refusés ⇒ `AnalysisSettings` ; base ⇒ comme `From<StoreError>`.
    fn from(e: AnalyzeError) -> OpenError {
        match e {
            AnalyzeError::Config(e) => OpenError::AnalysisSettings(e),
            AnalyzeError::Store(e) => e.into(),
        }
    }
}

impl From<StoreError> for OpenError {
    /// Base supprimée ⇒ `Abandoned` ; le reste ⇒ `Workspace`.
    fn from(e: StoreError) -> OpenError {
        match e {
            StoreError::Discarded => OpenError::Abandoned,
            other => OpenError::Workspace(other),
        }
    }
}

/// Échec d'une requête d'alignement, propre au registre (indépendant du format ; `ma_ts`
/// convertie par `From`).
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum AlignError {
    /// La piste n'est pas une vidéo du média.
    #[error("vidéo inconnue")]
    UnknownVideo,
    /// L'image n'est pas (encore) publiée.
    #[error("image non publiée")]
    NotPublished,
    /// Vidéo qu'aucun programme ne déclare (plus). Depuis M8-0, jamais rendu pour une vidéo d'un
    /// programme : chacune est alignée dans son propre repère.
    #[error("vidéo qu'aucun programme ne déclare")]
    NotReferenceVideo,
    /// Compromis de M7 (image jumelle dans la vidéo de référence du programme), retiré en M8-0 :
    /// plus jamais rendu par l'alignement ; gardé pour le contrat.
    #[error("pas d'image de même instant dans la vidéo de référence du programme")]
    NoReferenceFrame,
    #[error(transparent)]
    Store(StoreError),
}

impl From<ma_ts::AlignError> for AlignError {
    fn from(e: ma_ts::AlignError) -> AlignError {
        match e {
            ma_ts::AlignError::UnknownVideo => AlignError::UnknownVideo,
            ma_ts::AlignError::NotPublished => AlignError::NotPublished,
            ma_ts::AlignError::NotReferenceVideo => AlignError::NotReferenceVideo,
            ma_ts::AlignError::NoReferenceFrame => AlignError::NoReferenceFrame,
            ma_ts::AlignError::Store(e) => AlignError::Store(e),
        }
    }
}

impl From<StoreError> for AlignError {
    fn from(e: StoreError) -> AlignError {
        AlignError::Store(e)
    }
}

/// Informations d'une image (entrée de l'index d'une piste vidéo), indépendantes du format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // propriétés indépendantes, une par champ
pub struct FrameInfo {
    pub entry: FrameEntry,
    /// Octet du fichier (TS : paquet du début du PES ; ES brut : début de l'entrée).
    pub offset: u64,
    /// Numéro du paquet à `offset` (TS) ; `None` sans paquets (ES brut).
    pub packet: Option<u64>,
    /// PTS du flux (`pts_raw`, 90 kHz), jamais celui de l'index ; `None` sans horodatage (ES
    /// brut) ou au PTS inconnu (image perdue).
    pub pts: Option<i64>,
    /// DTS du flux ; `None` pour un PTS estimé ou sans horodatage.
    pub dts: Option<i64>,
    /// `pts_source != StampSource::Read`.
    pub pts_estimated: bool,
    /// Octets d'ES de l'entrée.
    pub size: u32,
    /// Des octets de l'entrée ont été perdus (TS) : `integrity != Integrity::Whole`.
    pub damaged: bool,
    pub params: ParamSet,
    /// 1, ou 2 pour une paire de champs.
    pub fields: u8,
    /// Sous-titres CEA-608/708 présents.
    pub captions: bool,
    pub integrity: Integrity,
    /// Origine de `pts` ; `Read`, sans objet, quand le format n'a pas d'horodatage.
    pub pts_source: StampSource,
    /// DTS déduit ; `None` quand `dts` est présent.
    pub dts_estimated: Option<i64>,
    /// D'autres images peuvent en dépendre. Connu pour un TS seulement ; faux ailleurs.
    pub reference: bool,
    /// Ce qui manque ou est abîmé et dont celle-ci peut dépendre (TS).
    pub depends_on: Option<DependsOn>,
}

/// Image située par sa position ([`MediaFile::locate_frame_on`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameAt {
    /// `decode_idx` de l'image qui contient la position.
    Frame(u32),
    /// Aucune image : position avant la première image, programme sans vidéo, autre format.
    None,
    /// Pas encore décidable : l'indexation doit avancer.
    Pending,
}

/// Média ouvert, quel que soit son format : pistes vidéo, sources d'AU, avancement de
/// l'indexation, alignement des autres pistes, base de travail.
pub trait MediaFile: Send + Sync {
    fn format(&self) -> FormatKind;
    /// Pistes vidéo connues à cet instant (la liste d'un TS grandit pendant l'indexation).
    fn videos(&self) -> Vec<VideoTrack>;
    /// Source d'AU de la piste `video` ; `None` si ce n'est pas (encore) une piste vidéo.
    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>>;
    /// Index des images de la piste `video` (navigation, fenêtres, piste montrée) : celui de
    /// [`MediaFile::source`], ou, pour une variante chiffrée (SAMPLE-AES, M8a), l'index du TS
    /// dont les AU ne se lisent pas (décodage et syntaxe refusés).
    fn index_source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.source(video)
    }
    fn progress(&self) -> Progress;
    /// Octets bruts `offset..offset + buf.len()` du contenu (ressource virtuelle d'une
    /// variante) ; `None` si le format ne les donne pas (détail d'un segment, M8a).
    fn read_bytes(&self, _offset: u64, _buf: &mut [u8]) -> Option<Result<(), ma_io::IoError>> {
        None
    }
    /// Attend la piste à montrer : sa 1re image publiée, ou la fin de l'indexation. Un média
    /// fermé pendant l'attente rend `Abandoned`, quel que soit le résultat de l'attente.
    ///
    /// # Errors
    /// `NoVideo` (aucune image), `Abandoned` (fermé), `Io`, `Workspace`.
    fn wait_first_frame(&self) -> Result<u32, OpenError>;
    /// Unités des autres pistes rattachées à l'image `pres_idx` de `video` (ES brut : aucune
    /// piste ; `Alignment::order` dit si `time` est un instant ou une clé interne).
    ///
    /// # Errors
    /// `UnknownVideo`, `NotPublished`, `NotReferenceVideo` (vidéo d'aucun programme), `Store` ;
    /// `NoReferenceFrame` n'est plus rendu (M8-0).
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError>;
    /// Le média s'ouvre sans vidéo : [`MediaFile::wait_first_frame`] rend `NoVideo`, mais
    /// l'ouverture ([`crate::Opener`]) réussit (MP4 audio seul, `mp4-no-video`). Faux par
    /// défaut : un TS ou un ES sans image reste un échec d'ouverture.
    fn opens_without_video(&self) -> bool {
        false
    }
    fn store(&self) -> &Arc<Store>;
    /// Arrête les analyses (contrôle de syntaxe, puis analyse de transport s'il y en a une), puis
    /// l'indexation, puis supprime la base (`Store::discard`), sans rien attendre (ni l'écrivain
    /// ni un fil) : une analyse en cours finit `Cancelled`, jamais `Failed` sur l'index annulé ou
    /// la base supprimée. Idempotent ; toute attente suivante rend `Abandoned`.
    fn close(&self);
    /// Informations de l'image `decode_idx` de la piste `video` ; `None` si ce n'est pas une
    /// piste vidéo ou si l'image n'est pas publiée.
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`, `BadRowLength`…).
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError>;
    /// Arrête l'indexation sans fermer : l'index publié reste lisible, la base reste ; l'index ne
    /// sera jamais complet.
    fn cancel_index(&self);
    /// Fin de l'indexation, sans attendre : `None` tant qu'elle tourne ; ensuite `Ok(())` ou son
    /// erreur (`Io`, `Workspace` ; `Abandoned` après [`MediaFile::cancel_index`] ou
    /// [`MediaFile::close`]). Lue avant [`MediaFile::progress`], une fin `Ok` va avec un index
    /// complet.
    fn index_end(&self) -> Option<Result<(), OpenError>>;
    /// Structure d'un TS et sa génération (elle avance à chaque republication de la structure) ;
    /// `None` pour un autre format.
    fn ts_structure(&self) -> Option<(TsStructure, u32 /* génération */)> {
        None
    }
    /// Vidéo par défaut du programme `program` d'un TS (`TsIndex::reference_video` : celle
    /// dont les images situent les messages du programme) ; `None` pour un programme sans vidéo
    /// ou inconnu, ou pour un autre format.
    fn reference_video(&self, program: u16) -> Option<u32> {
        let _ = program;
        None
    }
    /// Image de la vidéo par défaut du programme `program` d'un TS qui contient la position
    /// `offset` (`TsIndex::frame_at` sur la voie [`ma_store::ReadLane::Query`], index peut-être
    /// en cours) : son `decode_idx`, `None` si la position n'a pas (encore) d'image ou pour un
    /// autre format ; la règle de [`MediaFile::locate_frame_on`] (index complet, la dernière
    /// image contient tout ce qui la suit), sans distinguer l'attente de l'absence.
    /// [`MediaFile::frame_at_on`] sur la voie des requêtes.
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
    fn frame_at(&self, program: u16, offset: u64) -> Result<Option<u32>, StoreError> {
        self.frame_at_on(ma_store::ReadLane::Query, program, offset)
    }
    /// Image de la vidéo `video` qui porte l'instant `time` (horloge commune, 90 kHz) dans la
    /// période `seg` : son `decode_idx`, la 1re image de la période dont l'intervalle
    /// `[T, T + D)` (ceux de l'alignement) contient `time` ; `None` sans telle image publiée ou
    /// pour un format qui ne place pas ses événements par l'instant (TS : [`MediaFile::frame_at`]).
    /// Sert aux événements d'un MP4 (`emsg`, `emib`), placés par l'alignement.
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
    fn frame_at_time(&self, video: u32, seg: u32, time: i64) -> Result<Option<u32>, StoreError> {
        let _ = (video, seg, time);
        Ok(None)
    }
    /// [`MediaFile::frame_at`] sur la voie `lane` de la base (tâche de fond, export du rapport :
    /// [`ma_store::ReadLane::Analysis`]).
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
    fn frame_at_on(
        &self,
        lane: ma_store::ReadLane,
        program: u16,
        offset: u64,
    ) -> Result<Option<u32>, StoreError> {
        let _ = (lane, program, offset);
        Ok(None)
    }
    /// Image de la vidéo par défaut du programme `program` d'un TS qui contient la position
    /// `offset`, l'attente dite (`FrameAt::Pending`) : position après la dernière image publiée
    /// ou vidéo du programme pas encore connue, tant que l'indexation est en cours. Index
    /// complet, la dernière image contient tout ce qui la suit ; indexation arrêtée avant la fin
    /// (annulée, en échec), ce qui n'est pas situé ne le sera jamais (`FrameAt::None`). Autre
    /// format : `FrameAt::None`. [`MediaFile::frame_at_on`] suit la même règle.
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
    fn locate_frame_on(
        &self,
        lane: ma_store::ReadLane,
        program: u16,
        offset: u64,
    ) -> Result<FrameAt, StoreError> {
        let _ = (lane, program, offset);
        Ok(FrameAt::None)
    }
    /// Image de la vidéo `video` d'un TS qui contient la position `offset`, qu'elle soit ou non la
    /// vidéo par défaut de son programme : règle de [`MediaFile::locate_frame_on`]. Autre format,
    /// ou piste inconnue : `FrameAt::None`.
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
    fn locate_in_video_on(
        &self,
        lane: ma_store::ReadLane,
        video: u32,
        offset: u64,
    ) -> Result<FrameAt, StoreError> {
        let _ = (lane, video, offset);
        Ok(FrameAt::None)
    }
    /// Positions que [`MediaFile::locate_in_video_on`] situe dans l'image `decode_idx` de la vidéo
    /// `video` d'un TS : `[début, fin)`, `fin` = `None` (sans borne) pour la dernière image d'un
    /// index complet. `None` : aucune position n'y est (encore) située (image pas publiée, dernière
    /// image d'un index en cours ou arrêté avant la fin), ou autre format.
    ///
    /// # Errors
    /// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
    fn frame_span_on(
        &self,
        lane: ma_store::ReadLane,
        video: u32,
        decode_idx: u32,
    ) -> Result<Option<(u64, Option<u64>)>, StoreError> {
        let _ = (lane, video, decode_idx);
        Ok(None)
    }
    /// Analyse de transport (contrôles TR 101 290, débits) d'un flux de transport ; `None` pour
    /// un autre format.
    fn transport(&self) -> Option<Arc<TransportAnalysis>> {
        None
    }
    /// Arbres syntaxiques des images de la piste `video` ; `None` si ce n'est pas (encore) une
    /// piste vidéo, ou pour un format qui ne les donne pas.
    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let _ = video;
        None
    }
    /// Accès **de fond** aux arbres syntaxiques et aux données de la piste `video` (export d'une
    /// vue) : neuf à chaque appel, AU relues par le lecteur des passes de fond
    /// (`background_reader`), jamais par le cache de navigation, positions des entrées sur la
    /// voie des analyses, parcours de POC propre (voir `syntax.rs`). `None` comme
    /// [`MediaFile::syntax`].
    fn syntax_background(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let _ = video;
        None
    }
    /// Contrôle de syntaxe vidéo du média (toutes ses pistes vidéo) ; `None` pour un format qui
    /// ne le fait pas.
    fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> {
        None
    }
    /// Analyse des buffers de chaque vidéo du média ; `None` pour un format qui ne la connaît pas.
    fn buffers_analysis(&self) -> Option<Arc<BuffersAnalysis>> {
        None
    }

    /// Analyse de timing de chaque vidéo du média, d'après son index ; `None` pour un format qui ne la
    /// fait pas.
    fn timing_analysis(&self) -> Option<Arc<TimingAnalysis>> {
        None
    }
    /// Partie OTT du média (manifeste, variante ouverte, table des segments) ; `None` hors OTT.
    fn ott(&self) -> Option<&OttMedia> {
        None
    }
    /// Média ISO BMFF (MP4, MOV, fMP4, fragment seul ; arbre des boîtes, structure) ; `None`
    /// pour un autre format.
    fn bmff(&self) -> Option<&crate::bmff::BmffMedia> {
        None
    }
    /// Une passe de fichier retélécharge le média, en tout ou en partie : MP4 et fMP4 venus d'un serveur, TS en
    /// HTTP simple. Pas une variante HLS en TS, dont l'indexation a gardé les segments en cache, ni un petit fichier
    /// lu d'un bloc à l'ouverture, gardé en mémoire.
    fn downloaded(&self) -> bool {
        false
    }
    /// Index d'un flux de transport (époques, segments de PTS) ; `None` pour un autre format.
    fn ts_index(&self) -> Option<&Arc<ma_ts::TsIndex>> {
        None
    }
}

/// Lecteur d'un format.
pub trait FormatReader: Send + Sync {
    /// Nom stable du lecteur (identifiant, jamais affiché).
    fn name(&self) -> &'static str;
    /// Format reconnu dans `head` (au plus [`PROBE_BYTES`] octets), sinon `None`.
    fn detect(&self, head: &[u8]) -> Option<FormatKind>;
    /// Ouvre `input`, reconnu comme `kind`, sur la base `store` (qui appartient alors au média).
    ///
    /// # Errors
    /// Celles de l'ouverture du format ; `Unrecognized` pour une variante de [`Source`] que le
    /// lecteur ne sait pas lire.
    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError>;
}

/// Lecteurs essayés dans l'ordre ; le premier qui reconnaît la tête l'emporte. Les variantes
/// d'un manifeste ([`Registry::open_variant`]) sont lues par le lecteur TS du registre (réglages
/// de [`Registry::mvp_opts`] ; ceux par défaut pour [`Registry::with`]), celles en fMP4/CMAF
/// (`EXT-X-MAP`) par son lecteur BMFF (`bmff`).
pub struct Registry {
    readers: Vec<Box<dyn FormatReader>>,
    ts: TsReader,
    bmff: BmffReader,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("readers", &self.names())
            .finish()
    }
}

impl Registry {
    /// Lecteurs du MVP, dans l'ordre : HLS (tête `#EXTM3U`), DASH (racine `MPD`, R35), BMFF (MP4,
    /// MOV), TS, puis ES bruts
    /// (à compléter sans refonte : [`Registry::with`]).
    #[must_use]
    pub fn mvp_readers() -> Vec<Box<dyn FormatReader>> {
        Self::mvp_readers_with(OpenOptions::default())
    }

    fn ts_reader(o: &OpenOptions) -> TsReader {
        TsReader {
            analysis: o.analysis.clone(),
            syntax: o.syntax,
            background_reader: o.background_reader.clone(),
        }
    }

    fn bmff_reader(o: &OpenOptions) -> BmffReader {
        BmffReader {
            syntax: o.syntax,
            background_reader: o.background_reader.clone(),
            declared: o.declared,
            ..BmffReader::default()
        }
    }

    fn mvp_readers_with(o: OpenOptions) -> Vec<Box<dyn FormatReader>> {
        vec![
            Box::new(HlsReader::new(Self::ts_reader(&o)).with_bmff(Self::bmff_reader(&o))),
            Box::new(DashReader),
            Box::new(Self::bmff_reader(&o)),
            Box::new(Self::ts_reader(&o)),
            Box::new(EsReader {
                syntax: o.syntax,
                background_reader: o.background_reader,
            }),
        ]
    }

    /// Registre du MVP : HLS, DASH, BMFF, TS, puis ES bruts ; `mvp_with(AnalysisOptions::default())`.
    #[must_use]
    pub fn mvp() -> Registry {
        Registry::mvp_with(AnalysisOptions::default())
    }

    /// Registre du MVP dont le lecteur TS lance l'analyse de transport selon `analysis` ;
    /// `mvp_opts(OpenOptions { analysis, ..OpenOptions::default() })`.
    #[must_use]
    pub fn mvp_with(analysis: AnalysisOptions) -> Registry {
        Registry::mvp_opts(OpenOptions {
            analysis,
            ..OpenOptions::default()
        })
    }

    /// Registre du MVP ouvert selon `o` (analyse de transport, lancement de la syntaxe).
    #[must_use]
    pub fn mvp_opts(o: OpenOptions) -> Registry {
        Registry {
            ts: Self::ts_reader(&o),
            bmff: Self::bmff_reader(&o),
            readers: Self::mvp_readers_with(o),
        }
    }

    #[must_use]
    pub fn with(readers: Vec<Box<dyn FormatReader>>) -> Registry {
        Registry {
            readers,
            ts: TsReader::default(),
            bmff: BmffReader::default(),
        }
    }

    /// Variantes fMP4 de [`Registry::open_variant`] lues par `bmff` (limites abaissées par les
    /// tests).
    #[must_use]
    pub fn with_bmff(mut self, bmff: BmffReader) -> Registry {
        self.bmff = bmff;
        self
    }

    /// Noms des lecteurs, dans l'ordre.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.readers.iter().map(|r| r.name()).collect()
    }

    /// Premier lecteur qui reconnaît `head` : son rang et le format.
    #[must_use]
    pub fn detect(&self, head: &[u8]) -> Option<(usize, FormatKind)> {
        self.readers
            .iter()
            .enumerate()
            .find_map(|(i, r)| r.detect(head).map(|k| (i, k)))
    }

    /// `resolver.open` (permission refusée ⇒ `AccessDenied`, absente ⇒ `NotFound`), taille nulle
    /// ⇒ `Empty`, lecture
    /// de [`PROBE_BYTES`] au plus, `detect` (aucun ⇒ `Unrecognized`). Ne crée aucune base.
    ///
    /// # Errors
    /// `AccessDenied`, `NotFound`, `Empty`, `Io`, `Unrecognized`.
    pub fn probe(
        &self,
        loc: Location,
        resolver: Arc<dyn Resolver>,
    ) -> Result<(Input, usize, FormatKind), OpenError> {
        let input = Input::open(loc, resolver)?;
        let (reader, kind) = self.detect(&input.head).ok_or(OpenError::Unrecognized)?;
        Ok((input, reader, kind))
    }

    /// Comme [`Registry::probe`], au format imposé `choice` au lieu de la détection :
    /// [`ForcedFormat::Ts`] exige un TS dans la tête (`ma_ts::detect_format`, sinon
    /// `Unrecognized`) ; [`ForcedFormat::RawEs`] rend `FormatKind::RawEs(codec)` sans détection.
    /// Le lecteur est celui du registre qui porte le nom du format (`"ts"`, `"raw-es"`).
    ///
    /// # Errors
    /// `AccessDenied`, `NotFound`, `Empty`, `Io` ; `Unrecognized` (TS non reconnu, ou aucun
    /// lecteur du format dans le registre).
    pub fn probe_as(
        &self,
        loc: Location,
        resolver: Arc<dyn Resolver>,
        choice: ForcedFormat,
    ) -> Result<(Input, usize, FormatKind), OpenError> {
        let input = Input::open(loc, resolver)?;
        let (name, kind) = match choice {
            ForcedFormat::Ts => {
                let (format, start) = detect_format(&input.head).ok_or(OpenError::Unrecognized)?;
                (
                    TS_READER,
                    FormatKind::Ts {
                        format,
                        start: start as u64,
                    },
                )
            }
            ForcedFormat::RawEs(codec) => (RAW_ES_READER, FormatKind::RawEs(codec)),
        };
        let reader = self
            .readers
            .iter()
            .position(|r| r.name() == name)
            .ok_or(OpenError::Unrecognized)?;
        Ok((input, reader, kind))
    }

    /// Ouvre une ressource sondée par [`Registry::probe`] avec le lecteur `reader`, sur `store`.
    /// La base est supprimée si l'ouverture échoue (elle n'a alors rien à rapporter de plus que
    /// l'erreur).
    ///
    /// # Errors
    /// `Unrecognized` si `reader` n'est pas un rang du registre ; celles du lecteur.
    pub fn open_probed(
        &self,
        input: Input,
        reader: usize,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let Some(r) = self.readers.get(reader) else {
            store.discard();
            return Err(OpenError::Unrecognized);
        };
        let keep = Arc::clone(&store);
        r.open(input, kind, store).inspect_err(|_| keep.discard())
    }

    /// [`Registry::probe`], puis `ws.create_store(opts)` (erreur ⇒ `Workspace`), puis
    /// [`Registry::open_probed`].
    ///
    /// # Errors
    /// Celles de ces trois étapes.
    pub fn open(
        &self,
        loc: Location,
        resolver: Arc<dyn Resolver>,
        ws: &Arc<Workspace>,
        opts: StoreOptions,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let (mut input, reader, kind) = self.probe(loc, resolver)?;
        input.workspace = Some(Arc::clone(ws));
        let store = ws.create_store(opts).map_err(OpenError::Workspace)?;
        self.open_probed(input, reader, kind, store)
    }

    /// Ouvre une variante ou un rendu **depuis le manifeste déjà lu** (jamais de relecture de
    /// playlist, décision 3) : table des segments, ressource segmentée (`Identity`, cache et jeton
    /// de la session), lue avec les discontinuités de la table par le lecteur TS, ou par le
    /// lecteur BMFF pour une playlist à `EXT-X-MAP` (init puis fragments, segment par segment).
    /// Le média rendu a [`MediaFile::ott`] rempli. La base est supprimée si l'ouverture échoue.
    ///
    /// # Errors
    /// `NotFound` (variante ou rendu inconnu), `NotCopied` (absent d'une copie locale), `Io` (playlist injoignable à l'ouverture du
    /// manifeste, segments illisibles), `Abandoned` (jeton levé), `Unrecognized` (variante qui
    /// n'est ni un TS ni du fMP4), celles du lecteur TS.
    pub fn open_variant(
        &self,
        manifest: &Arc<OttManifest>,
        which: VariantRef,
        input: VariantInput,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let keep = Arc::clone(&store);
        crate::ott::open_variant((&self.ts, &self.bmff), manifest, which, input, store)
            .inspect_err(|_| keep.discard())
    }

    /// Rouvre `fragment` comme une variante d'un seul segment précédée de `init` (fichier ou
    /// URL), lue par le lecteur BMFF du registre (MP4.FRAG.01). Refus typé sans rien ouvrir si
    /// l'init est incompatible (`moov` en tête, pistes du fragment déclarées, codec vidéo pris en
    /// charge : `crate::bmff::fragment_only`) ; un contexte distant ne désigne pas de fichier
    /// local (Ruling 11 de M8a) : fragment en HTTP(S) et init local (chemin ou `file://`) sont
    /// refusés comme par `NetResolver::remote`, `Io(Net { kind: Refused })`, même si le
    /// résolveur de `input` ouvre les fichiers. Le média rendu n'a pas de partie OTT
    /// ([`MediaFile::ott`] vaut `None`). La base est supprimée si l'ouverture échoue.
    ///
    /// # Errors
    /// `InitIncompatible`, `Unrecognized` (`fragment` n'est pas un fragment seul), `NotFound`,
    /// `AccessDenied`, `Io` (refus du résolveur compris), `Abandoned` (jeton levé), celles de
    /// la lecture de la variante.
    pub fn open_with_init(
        &self,
        fragment: &Location,
        init: &Location,
        input: VariantInput,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let keep = Arc::clone(&store);
        self.with_init(fragment, init, input, store)
            .inspect_err(|_| keep.discard())
    }

    fn with_init(
        &self,
        fragment: &Location,
        init: &Location,
        input: VariantInput,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        if is_remote(fragment)
            && let Some(shown) = local_name(init)
        {
            return Err(OpenError::Io(IoError::Net {
                kind: ma_io::NetErrorKind::Refused,
                url: shown,
            }));
        }
        let (frag_url, init_url) = (location_url(fragment)?, location_url(init)?);
        let cancel = Arc::clone(&input.cancel);
        let limits = &self.bmff.limits;
        let src = input
            .resolver
            .open(fragment)
            .map_err(HeadError::from)
            .map_err(OpenError::from)?;
        // Le fragment est relu comme le segment entier d'une variante, borné par
        // `MAX_SEGMENT_BYTES` : au-delà, il serait absent et la nouvelle session vide. Refus
        // avant toute ouverture : la session du fragment seul reste ouverte.
        let limit = crate::ott::MAX_SEGMENT_BYTES;
        if src.len() > limit {
            return Err(OpenError::InitIncompatible(
                InitMismatch::FragmentTooLarge {
                    size: src.len(),
                    limit,
                },
            ));
        }
        let tracks = fragment_tracks(&src, limits, &cancel)?;
        check_init(&*input.resolver, init, (&src, &tracks), limits, &cancel)?;
        drop(src);
        crate::ott::open_single_fmp4(&self.bmff, frag_url, init_url, input, store)
    }
}

/// Ressource HTTP(S).
fn is_remote(loc: &Location) -> bool {
    matches!(loc, Location::Url(u) if matches!(u.scheme(), "http" | "https"))
}

/// Nom montré d'une ressource locale (chemin, ou URL `file://`) ; `None` pour une autre.
fn local_name(loc: &Location) -> Option<String> {
    match loc {
        Location::File(p) => Some(p.display().to_string()),
        Location::Url(u) if u.scheme() == "file" => Some(crate::ott::shown_url(u)),
        _ => None,
    }
}

/// URL d'une ressource désignée (chemin rendu absolu en `file://`) ; une variante ne l'est pas.
fn location_url(loc: &Location) -> Result<url::Url, OpenError> {
    match loc {
        Location::File(p) => std::path::absolute(p)
            .ok()
            .and_then(|p| url::Url::from_file_path(p).ok())
            .ok_or(OpenError::NotFound),
        Location::Url(u) => Ok(u.clone()),
        Location::Variant { .. } => Err(OpenError::Io(IoError::InvalidData(LOCATION_VARIANT))),
    }
}
