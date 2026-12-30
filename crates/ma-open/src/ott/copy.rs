//! Copie locale d'un contenu OTT (`NET.DL.02`, `NET.DL.03`, M8g `COPY.NAME.01`, `COPY.SAFE.01`,
//! `COPY.TABLE.01`) : manifestes et segments rapatriés dans un dossier que l'application crée et dont
//! elle choisit tous les noms ([`names`]).
//!
//! ```text
//! <destination>/<hôte assaini>-<date>/
//!   master.m3u8 | index.m3u8 | manifest.mpd   réécrit, pour tout lecteur
//!   v1/ index.m3u8, init.mp4, seg-00001.m4s…
//!   origine/                                  manifestes reçus, octet pour octet
//!   correspondance.txt                        nom local ↔ adresse ([`table`])
//! ```
//!
//! - **Plan HLS** ([`plan_hls`]) : le maître et les playlists médias choisies (variantes, rendus
//!   audio des groupes de ces variantes, playlists I-frame), lus une fois en parallèle
//!   ([`super::NET_CONNECTIONS`] requêtes au plus) ; chaque ressource une fois (une ressource lue par
//!   plages, `EXT-X-BYTERANGE`, est téléchargée entière) ; une clé n'est jamais téléchargée. Budget
//!   de lecture du manifeste (Ruling 14, comme [`super::open_manifest`]) : au plus
//!   [`MAX_MEDIA_PLAYLISTS`] playlists choisies, [`MAX_MANIFEST_TEXT_BYTES`] octets de texte et
//!   [`MAX_MANIFEST_SEGMENTS`] segments, deux fois [`MAX_MANIFEST_TEXT_BYTES`] octets de playlists
//!   réécrites, au plus [`MAX_URI_SPANS`] URI par ligne ; taille du plan (URL et nom local de chaque
//!   ressource) au plus deux fois [`MAX_MANIFEST_TEXT_BYTES`] octets, au plus [`MAX_PLAN_DIRS`]
//!   dossiers (bornes injectables : [`plan_hls_with`]) ; au-delà, [`CopyError::ManifestBudget`]. Les
//!   playlists des variantes non choisies sont lues ensuite, dans ce qui reste du budget, pour leur
//!   durée seule (0 : inconnue).
//! - **Plan d'un MPD** ([`plan_dash`], module `dash`).
//! - **Noms** : un dossier par playlist ou par modèle, à son rang dans le manifeste quel que soit le
//!   choix ; une adresse, un nom. L'extension suit le contenu : type du MPD, `EXT-X-MAP`, ou tête du
//!   premier segment.
//! - **Réécriture** (modules `hls` et `mpd`) : toute URI devient un nom fabriqué, une adresse absolue
//!   ou [`REFUSED_URI`]. Restent en ligne les clés, données de session, pilotage et intercalaires
//!   ([`CopyPlan::remote`]), et les variantes non choisies, que la table ne cite pas.
//! - **Refus** : une ressource qui n'est pas en `http(s)`, qui ne se résout pas ou dont l'adresse
//!   dépasse [`MAX_URI_BYTES`] n'est jamais demandée ; elle est comptée absente, avec sa ligne dans la
//!   table.
//! - **Destination** ([`check_destination`], module `place`) : seule partie du chemin que
//!   l'application ne choisit pas ; refusée si des lecteurs la liraient autrement que le disque.
//! - **Exécution** ([`run_copy`], module `run`) : dossier verrouillé et confiné ([`dir`]), table écrite
//!   avant le premier segment ; ce que la copie a écrit est prouvé par son journal (module `journal`).
//! - **Reprise et balayage** ([`resume`]).

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::ops::Range;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use ma_hls::{KeyMethod, MediaPlaylist, Playlist, RenditionKind, Uri, tag_attributes};
use ma_io::NetErrorKind;
use ma_net::{HttpClient, MAX_TEXT_BYTES, NetError};
use url::Url;

mod dash;
pub mod dir;
mod hls;
mod journal;
mod mpd;
pub mod names;
pub mod open;
mod place;
pub mod resume;
mod run;
pub mod table;

pub use dash::{CopyRep, DashCopyChoice, FileSizes, plan_dash, plan_dash_sized, plan_dash_with};
pub use place::{PathRisk, check_destination};
pub use run::{CopyBudget, CopyTarget, DISK_BLOCK, run_copy};

use dir::CopyDir;
use names::{Group, LocalName, Media, Names, Role};
use table::{ManifestLine, TableChoice, Why, fingerprint};

use super::{
    MAX_MANIFEST_SEGMENTS, MAX_MANIFEST_TEXT_BYTES, MAX_MEDIA_PLAYLISTS, MpdTime, NET_CONNECTIONS,
};

/// Relectures au plus d'une playlist réécrite ([`hls::localize`]). Une suffit d'ordinaire : elle ne
/// change rien ; les suivantes jugent ce que des lignes refusées ont raccourci.
const MAX_CONFINE_PASSES: u32 = 4;

/// URI écrite à la place d'une URI refusée : un schéma qu'aucun résolveur n'ouvre (la ressource
/// est absente de la copie ; l'URI d'origine reste lisible dans `origine/`).
pub const REFUSED_URI: &str = "media-analyzer-refused:";

/// Suffixe d'un fichier en cours d'écriture.
const PART_SUFFIX: &str = ".part";
/// Longueur maximale d'une adresse citée par une copie (telle qu'écrite, et une fois résolue), en
/// octets : au-delà, refusée (revue S14). La table n'en admet pas de beaucoup plus longue.
pub const MAX_URI_BYTES: usize = 4 << 10;
/// Attributs `URI` au plus sur une ligne (une balise légitime en a un) : au-delà, la playlist
/// est hors du budget du manifeste ([`CopyError::ManifestBudget`], revue S15).
pub const MAX_URI_SPANS: usize = 64;
/// Absents listés au plus (revue S16) ; au-delà, comptés ([`CopyOutcome::missing_more`]),
/// jamais tus (Ruling 13).
pub const MAX_MISSING_LISTED: usize = 10_000;
/// Fichiers étrangers cités au plus ([`CopyOutcome::foreign`]) ; au-delà, comptés.
pub const MAX_FOREIGN_LISTED: usize = 100;
/// Pas d'observation de l'annulation dans les boucles du plan (lignes, URI, segments).
const CANCEL_EVERY: u32 = 1024;
/// Octets au plus de l'URI d'origine gardés dans l'URL d'une URI refusée qui ne se résout pas.
const REFUSED_SHOWN_BYTES: usize = 256;
/// Dossiers distincts d'un plan, au plus (revue finale I-1) ; au-delà,
/// [`CopyError::ManifestBudget`]. Un MPD peut en demander un par Representation.
pub const MAX_PLAN_DIRS: u64 = 100_000;
/// Octets lus en tête d'un segment, pour reconnaître son type, une playlist ou un MPD.
const SNIFF_BYTES: usize = 512;
/// Début du premier segment au-delà duquel sa tête n'est pas demandée : un serveur sans `Range`
/// l'enverrait depuis le début.
const MAX_PROBE_OFFSET: u64 = 64 << 10;
/// Tranche d'observation de l'annulation par le fil de surveillance d'une copie.
const WATCH: Duration = Duration::from_millis(10);

/// Balises dont l'URI désigne une ressource copiée (les autres URI de balise restent
/// distantes : clés, données de session, parties et indications LL-HLS).
const COPIED_URI_TAGS: &[&str] = &["EXT-X-MAP", "EXT-X-MEDIA", "EXT-X-I-FRAME-STREAM-INF"];
/// Attributs d'une balise, autres que `URI`, dont la valeur est une URI qui reste distante :
/// orientation du contenu, publicités (interstitiels).
const REMOTE_URI_ATTRS: &[(&str, &[&str])] = &[
    ("EXT-X-CONTENT-STEERING", &["SERVER-URI"]),
    ("EXT-X-DATERANGE", &["X-ASSET-URI", "X-ASSET-LIST"]),
];

/// Une ressource à copier. Les manifestes sont à part ([`CopyPlan::pages`]).
#[derive(Clone, PartialEq, Eq)]
pub struct CopyItem {
    /// Adresse demandée.
    pub url: Url,
    /// Adresse finale connue au plan : celle d'une copie précédente ; à défaut, la demandée.
    pub last: Url,
    pub name: LocalName,
    pub kind: CopyKind,
    /// Ressource lue par plages (`EXT-X-BYTERANGE`) : téléchargée entière, sans le plafond d'un
    /// segment ([`super::MAX_SEGMENT_BYTES`]), dans le budget d'octets de la copie.
    pub ranged: bool,
}

impl std::fmt::Debug for CopyItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CopyItem")
            .field("url", &ma_core::mask_userinfo(self.url.as_str()))
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("ranged", &self.ranged)
            .finish_non_exhaustive()
    }
}

/// Sorte d'une ressource copiée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    Init,
    Segment,
}

/// Manifeste d'un plan : sa ligne de la table, son texte réécrit, et ses octets reçus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyPage {
    pub line: ManifestLine,
    pub text: String,
    pub received: Vec<u8>,
}

/// Ressource choisie que la copie n'aura pas, dès le plan : refusée, illisible, ou lacune.
#[derive(Clone, PartialEq, Eq)]
pub struct CopyAbsent {
    pub name: LocalName,
    pub why: Why,
    pub url: Url,
}

impl std::fmt::Debug for CopyAbsent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CopyAbsent")
            .field("name", &self.name)
            .field("why", &self.why)
            .field("url", &ma_core::mask_userinfo(self.url.as_str()))
            .finish()
    }
}

/// Variante d'un maître (fenêtre de choix) : rang, débit déclaré, résolution, durée (somme des
/// `EXTINF` ; 0 : inconnue, playlist illisible ou hors du budget de lecture).
#[derive(Debug, Clone, PartialEq)]
pub struct CopyVariant {
    pub rank: u32,
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    pub duration_s: f64,
}

/// Plan d'une copie.
#[derive(Clone, PartialEq)]
pub struct CopyPlan {
    pub format: ManifestKind,
    /// Ressources, chacune une fois.
    pub items: Vec<CopyItem>,
    /// Manifestes lus : la racine d'abord (celui demandé), puis les playlists.
    pub pages: Vec<CopyPage>,
    /// Choix fait, gardé par la table.
    pub choice: TableChoice,
    /// Adresses laissées en ligne : clés, données de session, pilotage, intercalaires.
    pub remote: Vec<Url>,
    /// Ressources choisies absentes dès le plan, chacune à son nom.
    pub absent: Vec<CopyAbsent>,
    /// Adresses que seules demandaient des Representations non copiables : la table dit pourquoi elles
    /// n'y sont pas.
    pub uncopiable: Vec<Url>,
    /// Σ `BANDWIDTH` × durée / 8 des variantes (et playlists I-frame) choisies, en octets ; le
    /// débit déclaré d'une variante couvre ses rendus (RFC 8216 §4.3.4.2). 0 pour une playlist
    /// média seule (aucun débit déclaré) : le budget d'octets de [`run_copy`] borne alors la
    /// copie.
    pub estimate_bytes: u64,
    /// Une playlist copiée est en direct : instantané de ce qui est listé.
    pub live: bool,
    /// URL demandée (origine).
    pub origin: Url,
    /// Ressources écartées dès le plan : URI refusées, playlists choisies illisibles,
    /// Representations non copiables ([`MAX_MISSING_LISTED`] au plus).
    pub missing: Vec<Missing>,
    /// Ressources écartées au-delà de [`MAX_MISSING_LISTED`] : comptées, non listées.
    pub missing_more: u64,
    /// Variantes du maître, choisies ou non (une seule, rang 0, pour une playlist média).
    pub variants: Vec<CopyVariant>,
    /// Representations du MPD, choisies ou non (vide pour HLS).
    pub reps: Vec<CopyRep>,
    /// Representations choisies encore lues sur le serveur : aucune, depuis que les noms sont
    /// fabriqués.
    pub online: u32,
    /// Éléments `xlink:href` du MPD : ni résolus ni copiés.
    pub xlinks: u32,
    /// Heure de la fenêtre d'un MPD en direct ; `None` pour tout autre plan.
    pub at: Option<MpdTime>,
}

/// Forme de journal : les adresses y sont masquées, les textes n'y sont pas.
impl std::fmt::Debug for CopyPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CopyPlan")
            .field("format", &self.format)
            .field("origin", &ma_core::mask_userinfo(self.origin.as_str()))
            .field("choice", &self.choice)
            .field("items", &self.items)
            .field("absent", &self.absent)
            .field("uncopiable", &self.uncopiable.len())
            .field("remote", &self.remote.len())
            .field("missing", &self.missing)
            .field("estimate_bytes", &self.estimate_bytes)
            .field("live", &self.live)
            .finish_non_exhaustive()
    }
}

impl CopyPlan {
    /// Fichiers que la copie compte : ressources et manifestes.
    #[must_use]
    pub fn files(&self) -> usize {
        self.items.len() + self.pages.len()
    }

    /// Un choix plus étroit peut réduire le plan.
    fn narrowable(&self) -> bool {
        self.variants.len() > 1 || self.reps.len() > 1
    }
}

/// Choix de l'utilisateur.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopyChoice {
    /// Rangs des variantes ; `None` : toutes.
    pub variants: Option<Vec<u32>>,
    /// Rendus audio (`EXT-X-MEDIA`) des groupes des variantes choisies.
    pub audio: bool,
    /// Playlists I-frame (`EXT-X-I-FRAME-STREAM-INF`).
    pub iframe: bool,
}

/// Origine d'une copie ouverte, tirée de sa table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOrigin {
    pub url: Url,
    pub live: bool,
    /// Heure de la copie : celle des fenêtres d'un MPD en direct ([`CopyPlan::at`]).
    pub at: Option<MpdTime>,
}

/// Progression d'une copie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyProgress {
    /// Fichiers traités (copiés, sautés car complets, ou notés absents).
    pub files_done: u32,
    pub files_total: u32,
    /// Octets des fichiers faits ou en cours, fichiers sautés (reprise) compris : affichage
    /// seulement.
    pub bytes: u64,
    pub bytes_estimate: u64,
    /// Place occupée par cette exécution, celle que le budget compte ([`CopyBudget`]) : corps
    /// écrits, un bloc par fichier et par dossier créé ; sans les fichiers sautés. C'est elle
    /// qui suit une réservation (revue de sécurité S18).
    pub occupied: u64,
}

/// Issue d'une copie finie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOutcome {
    /// Dossier de la copie (chemin complet).
    pub folder: PathBuf,
    /// Manifeste réécrit à ouvrir (chemin complet).
    pub manifest: PathBuf,
    /// Ressources absentes de la copie, avec leur raison : celles du plan d'abord, puis celles
    /// de la copie dans l'ordre du plan ([`MAX_MISSING_LISTED`] au plus).
    pub missing: Vec<Missing>,
    /// Ressources absentes au-delà de [`MAX_MISSING_LISTED`] : comptées, non listées.
    pub missing_more: u64,
    pub live: bool,
    /// [`CopyPlan::online`].
    pub online: u32,
    /// Fichiers d'une copie précédente repris : leur taille avait changé sur le serveur.
    pub replaced: u32,
    /// Fichiers d'une copie précédente que les réponses du serveur n'ont pas permis de juger (pas de taille,
    /// pas de réponse, erreur, taille contredite par le corps) : rien ne dit qu'ils sont encore les siens.
    pub unverified: u32,
    /// Fichiers de la copie abîmés depuis (leur taille n'était plus celle de la table, ou un manifeste
    /// n'avait plus son contenu), remplacés.
    pub repaired: u32,
    /// Fichiers du dossier qui ne sont pas de la copie ([`MAX_FOREIGN_LISTED`] au plus), et le compte
    /// des autres ; jamais touchés. Celui qui tient la place d'une ressource est dans `missing`.
    pub foreign: Vec<String>,
    pub foreign_more: u64,
}

/// Raison d'une ressource absente de la copie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingReason {
    /// Adresse refusée : fichier local, autre schéma, illisible ou trop longue.
    Refused,
    /// Échec réseau (statut, délai…) après les reprises.
    Unreachable(NetErrorKind),
    /// Ressource au-delà du plafond d'un segment (`limit` octets).
    TooLarge { limit: u64 },
    /// Corps d'un segment ou d'un init qui est une playlist ou un MPD ; ou, à la place d'un fichier abîmé,
    /// une page d'erreur, un corps vide ou du texte.
    NotMedia,
    /// Le modèle réécrit désignerait par ce nom une autre ressource : sa Representation n'est pas
    /// copiée.
    NameCollision,
    /// Representation dont les adresses ne se calculent pas, ou dont aucun MPD réécrit ne désignerait
    /// fidèlement les fichiers ; l'adresse est celle de sa première ressource, à défaut sa base.
    Uncopiable,
    /// Écriture locale impossible.
    Unwritable,
    /// Rien n'est écrit : `path`, dans la copie, est un lien symbolique, que la copie ne suit pas ;
    /// `outside` : il mène hors de la copie.
    Link { path: PathBuf, outside: bool },
    /// Rien n'est écrit : `path`, dans la copie, est un autre système de fichiers, monté là.
    Mount { path: PathBuf },
    /// Rien n'est écrit : `path` existe déjà et n'est pas de la copie.
    Occupied { path: PathBuf },
    /// Playlist illisible (pas une playlist média HLS).
    Unreadable,
}

/// Ressource absente de la copie, ou pas reçue, et sa raison.
#[derive(Clone, PartialEq, Eq)]
pub struct Missing {
    pub url: Url,
    pub reason: MissingReason,
    /// Son fichier, abîmé ou que le système refuse de lire, est toujours dans la copie.
    pub kept: bool,
}

impl std::fmt::Debug for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Missing")
            .field("url", &ma_core::mask_userinfo(self.url.as_str()))
            .field("reason", &self.reason)
            .field("kept", &self.kept)
            .finish()
    }
}

/// Absents : chacun une fois (empreinte de l'URL, test en temps constant), [`MAX_MISSING_LISTED`]
/// listés au plus, les suivants comptés.
#[derive(Default)]
struct MissingList {
    list: Vec<Missing>,
    seen: HashSet<u64>,
    more: u64,
}

impl MissingList {
    fn push(&mut self, url: Url, reason: MissingReason) {
        self.add(url, reason, false);
    }

    /// Pas reçue, mais son fichier reste ([`Missing::kept`]).
    fn kept(&mut self, url: Url, reason: MissingReason) {
        self.add(url, reason, true);
    }

    fn add(&mut self, url: Url, reason: MissingReason, kept: bool) {
        if !self.seen.insert(fnv1a(url.as_str())) {
            return;
        }
        if self.list.len() < MAX_MISSING_LISTED {
            self.list.push(Missing { url, reason, kept });
        } else {
            self.more = self.more.saturating_add(1);
        }
    }
}

/// Annulation observée une fois tous les [`CANCEL_EVERY`] pas.
struct Ticker<'a> {
    n: u32,
    cancel: &'a AtomicBool,
}

impl Ticker<'_> {
    fn tick(&mut self) -> bool {
        self.n = self.n.wrapping_add(1);
        self.n.is_multiple_of(CANCEL_EVERY) && self.cancel.load(Ordering::Relaxed)
    }
}

/// Échec d'une copie : réseau (annulation comprise : `Cancelled`), ou écriture locale.
#[derive(Debug)]
pub enum CopyError {
    Net(NetError),
    Io(std::io::Error),
    /// Budget d'octets de la copie dépassé, ou disque plein : `written` octets écrits par cette
    /// copie, `limit` octets permis.
    NoSpace {
        written: u64,
        limit: u64,
    },
    /// Manifeste au-delà du budget de lecture (`MAX_MEDIA_PLAYLISTS` playlists choisies,
    /// `MAX_MANIFEST_TEXT_BYTES` octets de texte, `MAX_MANIFEST_SEGMENTS` segments, deux fois
    /// `MAX_MANIFEST_TEXT_BYTES` octets de playlists réécrites ou de plan, [`MAX_PLAN_DIRS`]
    /// dossiers, [`MAX_URI_SPANS`] URI sur une ligne), ou que la table ne pourrait pas décrire ;
    /// `cause` dit laquelle, `master` si le manifeste est un maître (des variantes peuvent être
    /// écartées).
    ManifestBudget {
        cause: BudgetCause,
        master: bool,
    },
    /// Le chemin choisi se lirait autrement que sur le disque.
    Location {
        cause: LocationCause,
    },
    /// `path`, dans la copie, est un lien symbolique ; mêmes champs que [`MissingReason::Link`].
    Link {
        path: PathBuf,
        outside: bool,
    },
    /// Un manifeste ou un original irait à la place de `path`, déjà là et peut-être à
    /// l'utilisateur ; `folder` : c'est un dossier.
    Occupied {
        path: PathBuf,
        folder: bool,
    },
    /// `path`, dans la copie, est un autre système de fichiers, monté là.
    Mount {
        path: PathBuf,
    },
    /// Une autre copie s'écrit dans le dossier `path`.
    Busy {
        path: PathBuf,
    },
    /// La copie `copy`, déjà là, a besoin d'une playlist que le serveur ne rend plus (`net`) ; `page` : il
    /// rend autre chose à sa place. Ni complétée, ce qui la perdrait, ni doublée.
    LostPlaylist {
        copy: PathBuf,
        net: NetError,
        page: bool,
    },
}

/// Ce qui, dans le chemin de la destination, change de sens d'un lecteur à l'autre
/// ([`CopyError::Location`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationCause {
    /// Caractère hors de la liste admise : « ? », « # » (le chemin y est coupé), « \ », ou « & » suivi
    /// d'un « ; », ou seul dans un dossier qui sans lui serait vide, « . » ou « .. ».
    Character(char),
    /// MPD : identifiant de modèle (`$RepresentationID$`…), substitué dans tout le chemin (`FFmpeg`).
    Identifier,
    /// Dossier qui se lit « . » ou « .. » une fois décodé (`%2e%2e`).
    Dots,
}

/// Destination d'une copie, résolue une fois : liens suivis, « .. » réduits. C'est sous ce chemin
/// que [`run_copy`] écrit et rend son dossier ([`CopyOutcome::folder`]), et lui que juge
/// [`check_destination`] : un lien suivi de « .. » se lit alors de même par tout lecteur.
///
/// # Errors
/// Dossier courant introuvable (`dest` relatif), ou début de chemin illisible.
pub fn resolve_destination(dest: &Path) -> std::io::Result<PathBuf> {
    place::resolved(dest)
}

/// Borne du budget de lecture d'un manifeste atteinte ([`CopyError::ManifestBudget`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetCause {
    /// Playlists médias choisies.
    Playlists,
    /// Octets de texte lus.
    Text,
    /// Segments des playlists choisies.
    Segments,
    /// Octets de playlists réécrites (ou de leur contrôle final).
    Rewrite,
    /// URI sur une seule ligne.
    UrisPerLine,
    /// URI sur un seul élément d'un MPD (jamais par ligne : un MPD d'une ligne est normal).
    UrisPerElement,
    /// Taille du plan (URL et chemins locaux).
    Plan,
    /// Dossiers distincts du plan.
    Dirs,
    /// Representations d'un MPD, choisies ou non.
    Representations,
}

impl CopyError {
    /// Budget du manifeste qu'un choix de moins de variantes peut faire tenir : un maître, et
    /// une borne cumulée sur les playlists choisies (pas une ligne ou une playlist seule).
    #[must_use]
    pub fn fewer_variants_help(&self) -> bool {
        matches!(
            self,
            CopyError::ManifestBudget {
                cause: BudgetCause::Playlists
                    | BudgetCause::Text
                    | BudgetCause::Segments
                    | BudgetCause::Plan
                    | BudgetCause::Dirs,
                master: true,
            }
        )
    }
}

/// Budget du manifeste dépassé.
fn over(cause: BudgetCause, master: bool) -> CopyError {
    CopyError::ManifestBudget { cause, master }
}

impl From<NetError> for CopyError {
    fn from(e: NetError) -> CopyError {
        CopyError::Net(e)
    }
}

/// Budget de lecture du manifeste d'un plan ([`plan_hls_with`]) ; [`Default`] : les bornes
/// du produit (Ruling 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanLimits {
    /// Playlists médias choisies, au plus.
    pub media_playlists: usize,
    /// Octets de texte lus (maître et playlists), au plus.
    pub text_bytes: u64,
    /// Segments des playlists choisies, au plus.
    pub segments: u64,
    /// Octets des playlists réécrites (somme), au plus.
    pub rewrite_bytes: u64,
    /// Taille du plan, au plus : somme des longueurs de l'URL et du chemin local de chaque
    /// ressource (revue finale I-2).
    pub plan_bytes: u64,
    /// Dossiers distincts du plan, au plus (revue finale I-1).
    pub dirs: u64,
    /// Representations d'un MPD, choisies ou non, au plus : autant que de variantes d'un maître.
    pub representations: usize,
}

impl Default for PlanLimits {
    fn default() -> PlanLimits {
        PlanLimits {
            media_playlists: MAX_MEDIA_PLAYLISTS,
            text_bytes: MAX_MANIFEST_TEXT_BYTES,
            segments: MAX_MANIFEST_SEGMENTS,
            rewrite_bytes: 2 * MAX_MANIFEST_TEXT_BYTES,
            plan_bytes: 2 * MAX_MANIFEST_TEXT_BYTES,
            dirs: MAX_PLAN_DIRS,
            representations: ma_hls::MAX_VARIANTS_PER_PLAYLIST,
        }
    }
}

/// Réécriture rendue par [`rewrite_any`].
#[doc(hidden)]
pub struct AnyRewrite {
    pub text: String,
    /// Noms donnés aux ressources copiées, tels qu'une playlist les écrit ; pas pour un MPD, dont les
    /// modèles désignent plusieurs fichiers.
    pub names: HashSet<String>,
    /// Adresses laissées en ligne, telles qu'écrites dans le manifeste, chacune une fois,
    /// fragment à part.
    pub kept: HashSet<String>,
}

/// Réécrit un manifeste quelconque comme le ferait un plan, sans réseau : entrée de la cible de fuzzing
/// `copy_rewrite`, seule raison d'être publique. `draw` tire le sort de chaque ressource. `None` : le
/// manifeste ne se lit pas, ou sort des bornes.
#[doc(hidden)]
#[must_use]
pub fn rewrite_any(text: &str, base: &Url, dash: bool, draw: u8) -> Option<AnyRewrite> {
    if dash {
        return dash::rewrite_any(text, base, draw);
    }
    let names = std::cell::RefCell::new((Names::new(), HashSet::new()));
    let fate = |url: &Url| {
        if (url.as_str().len() + usize::from(draw)).is_multiple_of(4) {
            return hls::Fate::Remote;
        }
        let (names, given) = &mut *names.borrow_mut();
        let name = names.name("v1", Role::Segment, Media::Ts, url);
        name.map_or(hls::Fate::Remote, |name| {
            given.insert(name.clone());
            hls::Fate::Local(name)
        })
    };
    let at = fabricated("v1/index.m3u8");
    let (mut room, cancel) = (PlanLimits::default().rewrite_bytes, AtomicBool::new(false));
    let out = hls::localize(text, base, &at, &fate, &mut room, &cancel).ok()?;
    let given = names.into_inner().1;
    Some(AnyRewrite {
        text: out.text,
        names: given.iter().map(|n: &LocalName| n.from(&at)).collect(),
        kept: out.kept.iter().map(hls::absolute).collect(),
    })
}

fn web(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
}

fn net_error(kind: NetErrorKind, url: &Url, detail: &str) -> NetError {
    NetError {
        kind,
        url: url.to_string(),
        detail: detail.to_string(),
        write: None,
    }
}

fn cancelled(url: &Url) -> CopyError {
    CopyError::Net(net_error(NetErrorKind::Cancelled, url, ""))
}

/// URL d'une URI refusée qui ne se résout pas (ou trop longue) : [`REFUSED_URI`] suivi de
/// l'URI d'origine encodée (ses [`REFUSED_SHOWN_BYTES`] premiers octets), pour la liste des
/// absents.
fn refused_url(written: &str) -> Url {
    let mut end = written.len().min(REFUSED_SHOWN_BYTES);
    while !written.is_char_boundary(end) {
        end -= 1;
    }
    let mut s = String::from(REFUSED_URI);
    for b in written[..end].bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            s.push(char::from(b));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            s.push('%');
            s.push(char::from(HEX[usize::from(b >> 4)]));
            s.push(char::from(HEX[usize::from(b & 15)]));
        }
    }
    Url::parse(&s).unwrap_or_else(|_| Url::parse(REFUSED_URI).expect("URL constante"))
}

/// Décodage `%xx` d'un segment ; `None` si le résultat n'est pas de l'UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| char::from(c).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(u8::try_from(h << 4 | l).unwrap_or(0));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Empreinte FNV-1a 64 bits (noms locaux déterministes d'une URL à requête).
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Plages des URI d'une ligne (sans sa fin de ligne) : attributs `URI` des balises `#EXT`
/// (`remote` : balise dont l'URI reste distante) et ceux de [`REMOTE_URI_ATTRS`], ou la ligne
/// d'URI entière (espaces exclus).
fn uri_spans(body: &str) -> Vec<(Range<usize>, bool)> {
    let t = body.trim();
    if t.is_empty() {
        return Vec::new();
    }
    if let Some(tag) = t.strip_prefix('#') {
        if !tag.starts_with("EXT") {
            return Vec::new();
        }
        let name = tag.split(':').next().unwrap_or_default();
        let remote = !COPIED_URI_TAGS.contains(&name);
        let others = REMOTE_URI_ATTRS
            .iter()
            .find(|(tag, _)| *tag == name)
            .map_or(&[][..], |(_, attrs)| *attrs);
        return tag_attributes(body)
            .into_iter()
            .filter_map(|a| match a.name {
                "URI" => Some((a.value, remote)),
                n if others.contains(&n) => Some((a.value, true)),
                _ => None,
            })
            .collect();
    }
    let start = t.as_ptr() as usize - body.as_ptr() as usize;
    vec![(start..start + t.len(), false)]
}

/// Texte réécrit, construit de gauche à droite : chaque morceau est décompté de `room` (octets
/// encore permis) avant d'être ajouté, `ManifestBudget` dès qu'il manquerait (revue S15).
struct Output<'t, 'r> {
    text: &'t str,
    out: String,
    /// Octets de `text` déjà passés.
    at: usize,
    room: &'r mut u64,
    changed: bool,
}

impl<'t, 'r> Output<'t, 'r> {
    fn new(text: &'t str, room: &'r mut u64) -> Output<'t, 'r> {
        Output {
            text,
            out: String::with_capacity(text.len().min(1 << 20) + 64),
            at: 0,
            room,
            changed: false,
        }
    }

    fn take(&mut self, n: usize) -> Result<(), CopyError> {
        let n = n as u64;
        if n > *self.room {
            return Err(over(BudgetCause::Rewrite, false));
        }
        *self.room -= n;
        Ok(())
    }

    /// Texte gardé jusqu'à l'octet `to`.
    fn keep(&mut self, to: usize) -> Result<(), CopyError> {
        self.take(to - self.at)?;
        self.out.push_str(&self.text[self.at..to]);
        self.at = to;
        Ok(())
    }

    /// `by` à la place des octets `range` (à partir de [`Self::at`]).
    fn replace(&mut self, range: &Range<usize>, by: &str) -> Result<(), CopyError> {
        self.keep(range.start)?;
        self.take(by.len())?;
        self.out.push_str(by);
        self.at = range.end;
        self.changed = true;
        Ok(())
    }

    /// Texte entier ; `None` si rien n'a changé.
    fn finish(mut self) -> Result<Option<String>, CopyError> {
        self.keep(self.text.len())?;
        Ok(self.changed.then_some(self.out))
    }
}

/// Remplace, ligne à ligne, chaque URI de la playlist HLS `text` par ce que `decide` rend
/// (`None` : gardée ; ses booléens : URI qui reste distante, valeur d'attribut sans guillemets), et
/// chaque ligne que d'autres lecteurs liraient autrement ([`hls::line`]) ; rend ces lignes comme
/// refusées ; texte `None` si rien ne change. Sortie bornée par `room` ([`Output`]),
/// `ManifestBudget` au-delà de [`MAX_URI_SPANS`] URI sur une ligne ; `cancel` observé toutes les
/// [`CANCEL_EVERY`] lignes ou URI.
fn map_uris(
    text: &str,
    room: &mut u64,
    cancel: &AtomicBool,
    on_cancel: &Url,
    mut decide: impl FnMut(&str, bool, bool) -> Option<String>,
) -> Result<Rewritten, CopyError> {
    let mut out = Output::new(text, room);
    let mut refused = Vec::new();
    let mut ticker = Ticker { n: 0, cancel };
    // Le BOM reste, hors de la 1re ligne.
    let mut start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    for line in text[start..].split_inclusive('\n') {
        if ticker.tick() {
            return Err(cancelled(on_cancel));
        }
        let body = line.trim_end_matches(['\n', '\r']);
        let found = uri_spans(body);
        if found.len() > MAX_URI_SPANS {
            return Err(over(BudgetCause::UrisPerLine, false));
        }
        match hls::line(body, found.iter().map(|(range, _)| range.clone())) {
            hls::Line::Same => {}
            hls::Line::Blank(n) => out.replace(&(start..start + n), "")?,
            hls::Line::Refused(by) => {
                refused.push(refused_url(body.trim()));
                out.replace(&(start..start + body.len()), &by)?;
            }
        }
        for (span, remote) in found {
            if ticker.tick() {
                return Err(cancelled(on_cancel));
            }
            let mut range = start + span.start..start + span.end;
            if range.start < out.at {
                continue;
            }
            let written = &body[span.clone()];
            let uri_line = !body.trim_start().starts_with('#');
            let bare = !uri_line && !body[..span.start].ends_with('"');
            let by = decide(written, remote, bare).or_else(|| {
                // Un blanc devant une adresse absolue en cache le schéma.
                (uri_line && span.start > 0 && Url::parse(written).is_ok())
                    .then(|| written.to_owned())
            });
            if let Some(by) = by {
                // Ligne d'URI : les blancs qui l'entourent partent avec l'ancien texte.
                if uri_line {
                    range = start..start + body.len();
                }
                out.replace(&range, &by)?;
            }
        }
        start += line.len();
        out.keep(start)?;
    }
    Ok(Rewritten {
        text: out.finish()?,
        refused,
    })
}

/// Playlist réécrite : texte (`None` : inchangé) et URL des URI refusées.
struct Rewritten {
    text: Option<String>,
    refused: Vec<Url>,
}

/// Texte d'une playlist et, si elle n'est pas en UTF-8 (défaut du serveur, RFC 8216 §4.1), ses octets
/// reçus.
type PageText = (String, Option<Vec<u8>>);

/// Texte d'une playlist (au plus [`MAX_TEXT_BYTES`]) et son URL finale.
fn fetch_text(
    client: &HttpClient,
    url: &Url,
    cancel: &AtomicBool,
) -> Result<(Url, PageText), NetError> {
    let (final_url, body) = client.get_final(url, None, MAX_TEXT_BYTES, cancel)?;
    let page = match String::from_utf8(body) {
        Ok(text) => (text, None),
        Err(e) => {
            let bytes = e.into_bytes();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            (text, Some(bytes))
        }
    };
    Ok((final_url, page))
}

/// Lecture d'une playlist : texte et URL finale, échec, ou non lue faute de budget.
enum Got {
    Text(Url, PageText),
    Failed(NetErrorKind),
    OverBudget,
}

/// Textes de `urls`, [`NET_CONNECTIONS`] requêtes au plus en même temps, dans le budget de
/// texte `used`/`limit` : la lecture qui le dépasse et les suivantes valent
/// [`Got::OverBudget`] (plus aucune requête ne part).
fn fetch_all(
    client: &HttpClient,
    urls: &[Url],
    used: &AtomicU64,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<Vec<Got>, CopyError> {
    let next = AtomicUsize::new(0);
    let over = AtomicBool::new(false);
    let slots: Vec<Mutex<Option<Got>>> = urls.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..NET_CONNECTIONS.min(urls.len()) {
            s.spawn(|| {
                loop {
                    if cancel.load(Ordering::SeqCst) || over.load(Ordering::SeqCst) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= urls.len() {
                        break;
                    }
                    let got = match fetch_text(client, &urls[i], cancel) {
                        Ok((u, t)) => {
                            let n = t.0.len() as u64;
                            if used.fetch_add(n, Ordering::SeqCst).saturating_add(n) > limit {
                                over.store(true, Ordering::SeqCst);
                                Got::OverBudget
                            } else {
                                Got::Text(u, t)
                            }
                        }
                        Err(e) => Got::Failed(e.kind),
                    };
                    *slots[i].lock().unwrap_or_else(PoisonError::into_inner) = Some(got);
                }
            });
        }
    });
    if cancel.load(Ordering::SeqCst) {
        // `urls` n'est jamais vide (appelants).
        return Err(cancelled(&urls[0]));
    }
    Ok(slots
        .into_iter()
        .map(|s| {
            match s.into_inner().unwrap_or_else(PoisonError::into_inner) {
                Some(Got::Failed(NetErrorKind::Cancelled)) => None,
                g => g,
            }
            .unwrap_or(Got::OverBudget)
        })
        .collect())
}

/// Playlist ou MPD lu, à réécrire une fois le plan connu.
struct Pending {
    line: ManifestLine,
    text: String,
    received: Option<Vec<u8>>,
    /// Playlist média en direct : écrite finie ([`hls::ended`]).
    live: bool,
}

/// Plan en construction.
struct Builder {
    limits: PlanLimits,
    names: Names,
    items: Vec<CopyItem>,
    /// Rang de chaque nom dans `items`.
    at: HashMap<LocalName, usize>,
    /// Dossiers du plan (revue finale I-1).
    dirs: HashSet<String>,
    /// Taille du plan : adresse et nom local de chaque ressource (revue finale I-2).
    plan_bytes: u64,
    pending: Vec<Pending>,
    absent: Vec<CopyAbsent>,
    remote: Vec<Url>,
    missing: MissingList,
    live: bool,
    segments: u64,
    /// Le manifeste lu est un maître, ou un MPD à plusieurs Representations.
    master: bool,
}

impl Builder {
    fn new(limits: PlanLimits, names: Names) -> Builder {
        Builder {
            limits,
            names,
            items: Vec::new(),
            at: HashMap::new(),
            dirs: HashSet::new(),
            plan_bytes: 0,
            pending: Vec::new(),
            absent: Vec::new(),
            remote: Vec::new(),
            missing: MissingList::default(),
            live: false,
            segments: 0,
            master: false,
        }
    }

    /// Compte une ligne du plan ; `ManifestBudget` au-delà des bornes.
    fn count(&mut self, url: &Url, name: &LocalName) -> Result<(), CopyError> {
        let size = (url.as_str().len() + name.as_str().len()) as u64;
        self.plan_bytes = self.plan_bytes.saturating_add(size);
        if self.plan_bytes > self.limits.plan_bytes {
            return Err(over(BudgetCause::Plan, self.master));
        }
        if let Some((folder, _)) = name.as_str().split_once('/')
            && !self.dirs.contains(folder)
        {
            self.dirs.insert(folder.to_owned());
            if self.dirs.len() as u64 > self.limits.dirs {
                return Err(over(BudgetCause::Dirs, self.master));
            }
        }
        Ok(())
    }

    /// Ressource `url` rangée en `name`, une fois.
    fn push(
        &mut self,
        url: Url,
        name: LocalName,
        kind: CopyKind,
        ranged: bool,
    ) -> Result<(), CopyError> {
        if let Some(&i) = self.at.get(&name) {
            self.items[i].ranged |= ranged;
            return Ok(());
        }
        self.count(&url, &name)?;
        self.at.insert(name.clone(), self.items.len());
        self.items.push(CopyItem {
            last: url.clone(),
            url,
            name,
            kind,
            ranged,
        });
        Ok(())
    }

    /// Ressource choisie que la copie n'aura pas : elle garde un nom et sa cause.
    fn absent(&mut self, url: Url, name: LocalName, why: Why) -> Result<(), CopyError> {
        self.count(&url, &name)?;
        self.absent.push(CopyAbsent { name, why, url });
        Ok(())
    }

    /// Ressource `uri` (segment, init) d'une playlist, rangée dans `folder` ; `gap` : déclarée absente.
    fn resource(
        &mut self,
        uri: &Uri,
        folder: &str,
        (role, media): (Role, Media),
        ranged: bool,
        gap: bool,
    ) -> Result<(), CopyError> {
        let kind = match role {
            Role::Init => CopyKind::Init,
            _ => CopyKind::Segment,
        };
        let (url, why) = match resolved(uri) {
            Ok(url) => (url, gap.then_some(Why::Gap)),
            Err(url) => (url, Some(Why::Net(NetErrorKind::Refused))),
        };
        let Some(name) = self.names.name(folder, role, media, &url) else {
            // Ni numéro ni instant ici : un nom libre se trouve toujours.
            return Ok(());
        };
        match why {
            None => self.push(url, name, kind, ranged),
            Some(why) => {
                if why != Why::Gap {
                    self.missing.push(url.clone(), MissingReason::Refused);
                }
                self.absent(url, name, why)
            }
        }
    }

    /// Manifeste reçu, à ranger en `local`.
    fn page(
        &mut self,
        url: &Url,
        last: &Url,
        local: LocalName,
        (text, received): PageText,
    ) -> Result<(), CopyError> {
        if url.as_str().len() > MAX_URI_BYTES || last.as_str().len() > MAX_URI_BYTES {
            return Err(over(BudgetCause::Plan, self.master));
        }
        self.count(url, &local)?;
        let original = format!("origine/{}", local.as_str().replace('/', "-"));
        self.pending.push(Pending {
            line: ManifestLine {
                original: fabricated(&original),
                local,
                sha256: fingerprint(received.as_deref().unwrap_or(text.as_bytes())),
                url: url.clone(),
                last: last.clone(),
            },
            text,
            received,
            live: false,
        });
        Ok(())
    }

    /// Inits et segments de la playlist média `media` rangée dans `folder` ; `probed` : type de ses
    /// segments sans `EXT-X-MAP`.
    fn media(
        &mut self,
        url: &Url,
        folder: &str,
        media: &MediaPlaylist,
        probed: Media,
        cancel: &AtomicBool,
    ) -> Result<(), CopyError> {
        self.live |= media.is_live();
        let mut ticker = Ticker { n: 0, cancel };
        for seg in &media.segments {
            if ticker.tick() {
                return Err(cancelled(url));
            }
            let mut kind = probed;
            if let Some(map) = &seg.map {
                kind = Media::Segment;
                let init = (Role::Init, kind);
                self.resource(&map.uri, folder, init, map.byterange.is_some(), seg.gap)?;
            }
            let segment = (Role::Segment, kind);
            let ranged = seg.byterange.is_some();
            self.resource(&seg.uri, folder, segment, ranged, seg.gap)?;
        }
        Ok(())
    }

    /// Compte les segments d'une playlist choisie, dont la page vient d'être ajoutée.
    fn listed(&mut self, media: &MediaPlaylist) -> Result<(), CopyError> {
        if let Some(page) = self.pending.last_mut() {
            page.live = media.is_live();
        }
        self.segments = self.segments.saturating_add(media.segments.len() as u64);
        if self.segments > self.limits.segments {
            return Err(over(BudgetCause::Segments, self.master));
        }
        Ok(())
    }

    /// Playlists réécrites ; `playlists` : nom de chaque playlist choisie, par son adresse. Les URI
    /// refusées sont comptées absentes. `ManifestBudget` au-delà de `limits.rewrite_bytes` octets
    /// réécrits en tout.
    fn rewritten(
        &mut self,
        playlists: &HashMap<String, LocalName>,
        cancel: &AtomicBool,
    ) -> Result<Vec<CopyPage>, CopyError> {
        // Chaque playlist est lue deux fois au moins ([`hls::localize`]).
        let mut room = self.limits.rewrite_bytes.saturating_mul(2);
        let mut left = self.limits.rewrite_bytes;
        let mut out = Vec::with_capacity(self.pending.len());
        let mut kept = HashSet::new();
        for p in std::mem::take(&mut self.pending) {
            let r = {
                let fate = |u: &Url| match playlists.get(key(u)).or_else(|| self.names.get(u)) {
                    Some(name) => hls::Fate::Local(name.clone()),
                    None => hls::Fate::Remote,
                };
                hls::localize(
                    &p.text,
                    &p.line.last,
                    &p.line.local,
                    &fate,
                    &mut room,
                    cancel,
                )?
            };
            let text = if p.live { hls::ended(r.text) } else { r.text };
            left = left
                .checked_sub(text.len() as u64)
                .ok_or_else(|| over(BudgetCause::Rewrite, false))?;
            for u in r.refused {
                self.missing.push(u, MissingReason::Refused);
            }
            self.keep_remote(r.kept, &mut kept);
            out.push(p.rewritten(text));
        }
        Ok(out)
    }

    /// Adresses qui restent en ligne, chacune une fois ; une adresse trop longue pour la table n'y
    /// est pas.
    fn keep_remote(&mut self, urls: Vec<Url>, seen: &mut HashSet<String>) {
        for u in urls {
            if u.as_str().len() <= MAX_URI_BYTES && seen.insert(key(&u).to_owned()) {
                self.remote.push(u);
            }
        }
    }

    /// Absents, chacun une fois ; ce qui est aussi une ressource du plan ne l'est pas (une lacune
    /// citée ailleurs sans `EXT-X-GAP`).
    fn absents(&mut self) -> Vec<CopyAbsent> {
        let mut seen = HashSet::new();
        let mut all = std::mem::take(&mut self.absent);
        all.retain(|a| !self.at.contains_key(&a.name) && seen.insert(a.name.clone()));
        all
    }
}

impl Pending {
    fn rewritten(self, text: String) -> CopyPage {
        CopyPage {
            line: self.line,
            text,
            received: self.received.unwrap_or_else(|| self.text.into_bytes()),
        }
    }
}

/// Nom formé ici de textes de l'alphabet.
fn fabricated(name: &str) -> LocalName {
    LocalName::parse(name).expect("nom fabriqué")
}

/// Adresse comparée sans son fragment.
fn key(url: &Url) -> &str {
    &url[..url::Position::AfterQuery]
}

/// Adresse de la ressource `uri` ; `Err` : refusée (pas du `http(s)`, irrésoluble ou trop longue),
/// telle qu'à montrer.
fn resolved(uri: &Uri) -> Result<Url, Url> {
    let written = uri.as_written();
    match uri.url() {
        Ok(u) if written.len() <= MAX_URI_BYTES && u.as_str().len() <= MAX_URI_BYTES => {
            if web(&u) {
                Ok(u)
            } else {
                Err(u)
            }
        }
        _ => Err(refused_url(written)),
    }
}

/// Une tête à demander : l'adresse d'un segment, et le début de sa plage.
type Probe = (Url, u64);

/// Premier segment dont la tête dit le type de la playlist : présent, sans `EXT-X-MAP`, et lisible
/// (un segment chiffré en entier ne dit rien).
fn to_probe(media: &MediaPlaylist) -> Option<Probe> {
    let seg = media.segments.iter().find(|s| !s.gap && s.map.is_none())?;
    if seg
        .key
        .as_ref()
        .is_some_and(|k| k.method == KeyMethod::Aes128)
    {
        return None;
    }
    let start = seg.byterange.map_or(0, |r| r.offset);
    let url = resolved(&seg.uri).ok()?;
    (start <= MAX_PROBE_OFFSET).then_some((url, start))
}

/// Type d'un segment d'après sa tête : [`SNIFF_BYTES`] octets, une requête ; un échec ne dit rien.
fn probed(client: &HttpClient, (url, start): &Probe, cancel: &AtomicBool) -> Option<Media> {
    let range = *start..start + SNIFF_BYTES as u64;
    let (body, whole) = client.get_range_or_prefix(url, range, cancel).ok()?;
    let from = if whole {
        usize::try_from(*start).ok()?
    } else {
        0
    };
    Media::of_head(body.get(from..)?)
}

/// [`probed`] de chaque tête, [`NET_CONNECTIONS`] requêtes au plus à la fois.
fn probe_all(
    client: &HttpClient,
    heads: &[Option<Probe>],
    cancel: &AtomicBool,
) -> Vec<Option<Media>> {
    let next = AtomicUsize::new(0);
    let found: Vec<Mutex<Option<Media>>> = heads.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..NET_CONNECTIONS.min(heads.iter().flatten().count()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(head) = heads.get(i).filter(|_| !cancel.load(Ordering::SeqCst)) else {
                        break;
                    };
                    let Some(head) = head else { continue };
                    let media = probed(client, head, cancel);
                    *found[i].lock().unwrap_or_else(PoisonError::into_inner) = media;
                }
            });
        }
    });
    let take = |m: Mutex<Option<Media>>| m.into_inner().unwrap_or_else(PoisonError::into_inner);
    found.into_iter().map(take).collect()
}

fn duration(m: &MediaPlaylist) -> f64 {
    m.segments.iter().map(|s| s.duration).sum()
}

/// Octets estimés d'une variante : débit déclaré (bit/s) × durée.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn estimate(bandwidth: u64, duration_s: f64) -> u64 {
    let b = (bandwidth as f64 * duration_s / 8.0).ceil();
    if b.is_finite() && b > 0.0 {
        b as u64
    } else {
        0
    }
}

/// Raison d'une playlist média à lire.
#[derive(Clone, Copy)]
enum Purpose {
    Variant(usize),
    Audio,
    IFrame(usize),
}

/// Playlist média analysée, si `got` en est une.
fn parsed(got: Got) -> Result<(Url, PageText, MediaPlaylist), MissingReason> {
    match got {
        Got::Text(fb, t) => match ma_hls::parse(&t.0, &fb) {
            Ok((Playlist::Media(m), _)) => Ok((fb, t, m)),
            _ => Err(MissingReason::Unreadable),
        },
        Got::Failed(kind) => Err(MissingReason::Unreachable(kind)),
        Got::OverBudget => Err(MissingReason::Unreachable(NetErrorKind::TooLarge)),
    }
}

/// Lit le maître et les playlists choisies (lecture réseau annulable), forme le plan : chaque
/// ressource une fois (EXT-X-BYTERANGE : la ressource entière), clés jamais incluses. Les playlists
/// des variantes non choisies sont lues ensuite, dans le reste du budget, pour leur durée seule.
///
/// `names` : noms déjà donnés, ceux d'une copie à reprendre. `probe` : demander la tête du premier
/// segment de chaque playlist, dont dépend l'extension de ses fichiers ; au lancement seulement.
///
/// # Errors
/// `Net` : lecture de `master` (`Cancelled` si `cancel` est levé), `Refused` si `master` n'est
/// pas une URL `http(s)`, `Protocol` si ce n'est pas une playlist HLS ; `ManifestBudget` : playlists
/// choisies au-delà du budget de lecture du manifeste, ou adresse trop longue pour la table.
pub fn plan_hls(
    client: &HttpClient,
    master: &Url,
    choice: &CopyChoice,
    names: Names,
    probe: bool,
    cancel: &AtomicBool,
) -> Result<CopyPlan, CopyError> {
    let limits = PlanLimits::default();
    plan_hls_with(client, master, choice, names, probe, cancel, &limits)
}

/// Playlist média choisie : son adresse, ce qui la demande, son dossier.
struct Wanted {
    url: Url,
    purposes: Vec<Purpose>,
    folder: String,
}

/// [`plan_hls`] sous le budget de lecture `limits` (essais à petites bornes).
///
/// # Errors
/// Celles de [`plan_hls`].
#[allow(clippy::too_many_lines)] // un cas par sorte de playlist
pub fn plan_hls_with(
    client: &HttpClient,
    master: &Url,
    choice: &CopyChoice,
    names: Names,
    probe: bool,
    cancel: &AtomicBool,
    limits: &PlanLimits,
) -> Result<CopyPlan, CopyError> {
    if !web(master) {
        return Err(net_error(NetErrorKind::Refused, master, "URL hors http(s)").into());
    }
    let (base, text) = fetch_text(client, master, cancel)?;
    let used = AtomicU64::new(text.0.len() as u64);
    let (pl, _) = ma_hls::parse(&text.0, &base)
        .map_err(|_| net_error(NetErrorKind::Protocol, master, "pas une playlist HLS"))?;
    let mut b = Builder::new(*limits, names);
    let mut variants = Vec::new();
    let mut estimate_bytes = 0u64;
    let mut playlists: HashMap<String, LocalName> = HashMap::new();
    let types = |heads: &[Option<Probe>]| {
        if probe {
            probe_all(client, heads, cancel)
        } else {
            vec![None; heads.len()]
        }
    };
    match pl {
        Playlist::Media(m) => {
            variants.push(CopyVariant {
                rank: 0,
                bandwidth: 0,
                resolution: None,
                duration_s: duration(&m),
            });
            b.page(master, &base, fabricated("index.m3u8"), text)?;
            b.listed(&m)?;
            let kind = types(&[to_probe(&m)])[0];
            b.media(master, "", &m, kind.unwrap_or_else(|| by_url(&m)), cancel)?;
        }
        Playlist::Master(mp) => {
            b.master = true;
            b.page(master, &base, fabricated("master.m3u8"), text)?;
            let chosen = |i: usize| {
                choice
                    .variants
                    .as_ref()
                    .is_none_or(|v| u32::try_from(i).is_ok_and(|i| v.contains(&i)))
            };
            variants = mp
                .variants
                .iter()
                .enumerate()
                .map(|(i, v)| CopyVariant {
                    rank: u32::try_from(i).unwrap_or(u32::MAX),
                    bandwidth: v.bandwidth.unwrap_or(0),
                    resolution: v.resolution,
                    duration_s: 0.0,
                })
                .collect();
            let groups: HashSet<&str> = mp
                .variants
                .iter()
                .enumerate()
                .filter(|(i, _)| chosen(*i))
                .filter_map(|(_, v)| v.audio.as_deref())
                .collect();
            // Toutes les playlists, choisies ou non : chacune a le dossier de sa première citation,
            // au rang de celle-ci, quel que soit le choix.
            let listed = mp.variants.iter().enumerate().map(|(i, v)| {
                (
                    Some(&v.uri),
                    Purpose::Variant(i),
                    Group::Video,
                    i,
                    chosen(i),
                )
            });
            let audio = mp
                .renditions
                .iter()
                .filter(|r| r.kind == RenditionKind::Audio);
            let audio = audio.enumerate().map(|(i, r)| {
                let wanted = choice.audio && groups.contains(r.group_id.as_str());
                (r.uri.as_ref(), Purpose::Audio, Group::Audio, i, wanted)
            });
            let iframes = mp.iframe_variants.iter().enumerate().map(|(i, v)| {
                (
                    Some(&v.uri),
                    Purpose::IFrame(i),
                    Group::IFrame,
                    i,
                    choice.iframe,
                )
            });
            // Playlists choisies (une lecture par URL), puis les autres variantes (durées).
            // Index par URL (temps constant, revue S16) ; borne des playlists choisies tenue dès
            // qu'elle est franchie ; variantes non choisies : au plus autant (lues ensuite dans
            // ce qui reste de la borne).
            let mut folders: HashMap<String, String> = HashMap::new();
            let mut wanted: Vec<Wanted> = Vec::new();
            let mut wanted_at: HashMap<Url, usize> = HashMap::new();
            let mut others: Vec<(Url, Vec<usize>)> = Vec::new();
            let mut others_at: HashMap<Url, usize> = HashMap::new();
            let mut ticker = Ticker { n: 0, cancel };
            for (uri, purpose, group, i, want) in listed.chain(audio).chain(iframes) {
                if ticker.tick() {
                    return Err(cancelled(master));
                }
                let rank = u32::try_from(i + 1).unwrap_or(u32::MAX);
                let folder = b.names.folder(group, rank);
                let Some(uri) = uri else { continue };
                let u = match resolved(uri) {
                    Ok(mut u) => {
                        u.set_fragment(None);
                        u
                    }
                    Err(u) => {
                        if want {
                            b.missing.push(u, MissingReason::Refused);
                        }
                        continue;
                    }
                };
                let folder = folders.entry(key(&u).to_owned()).or_insert(folder);
                if want {
                    if let Some(&k) = wanted_at.get(&u) {
                        wanted[k].purposes.push(purpose);
                        continue;
                    }
                    if wanted.len() >= limits.media_playlists {
                        return Err(over(BudgetCause::Playlists, true));
                    }
                    wanted_at.insert(u.clone(), wanted.len());
                    wanted.push(Wanted {
                        url: u,
                        purposes: vec![purpose],
                        folder: folder.clone(),
                    });
                } else if let Purpose::Variant(i) = purpose {
                    match others_at.get(&u) {
                        Some(&k) => others[k].1.push(i),
                        None if others.len() < limits.media_playlists => {
                            others_at.insert(u.clone(), others.len());
                            others.push((u, vec![i]));
                        }
                        None => {}
                    }
                }
            }
            let urls: Vec<Url> = wanted.iter().map(|w| w.url.clone()).collect();
            let fetched = if urls.is_empty() {
                Vec::new()
            } else {
                fetch_all(client, &urls, &used, limits.text_bytes, cancel)?
            };
            let mut read: HashMap<Url, f64> = HashMap::new();
            let mut medias: Vec<(Wanted, MediaPlaylist)> = Vec::new();
            for (w, got) in wanted.into_iter().zip(fetched) {
                if matches!(got, Got::OverBudget) {
                    return Err(over(BudgetCause::Text, true));
                }
                let local = fabricated(&format!("{}/index.m3u8", w.folder));
                playlists.insert(key(&w.url).to_owned(), local.clone());
                // Une adresse finale trop longue pour la table ne se garde pas.
                let short = |r: (Url, PageText, MediaPlaylist)| {
                    let fits = r.0.as_str().len() <= MAX_URI_BYTES;
                    if fits {
                        Ok(r)
                    } else {
                        Err(MissingReason::Refused)
                    }
                };
                let (last, body, media) = match parsed(got).and_then(short) {
                    Ok(read) => read,
                    Err(reason) => {
                        b.absent(w.url.clone(), local, run::why(&reason))?;
                        b.missing.push(w.url, reason);
                        continue;
                    }
                };
                let d = duration(&media);
                read.insert(w.url.clone(), d);
                for p in &w.purposes {
                    match *p {
                        Purpose::Variant(i) => {
                            variants[i].duration_s = d;
                            estimate_bytes =
                                estimate_bytes.saturating_add(estimate(variants[i].bandwidth, d));
                        }
                        Purpose::IFrame(i) => {
                            let bw = mp.iframe_variants[i].bandwidth.unwrap_or(0);
                            estimate_bytes = estimate_bytes.saturating_add(estimate(bw, d));
                        }
                        Purpose::Audio => {}
                    }
                }
                b.page(&w.url, &last, local, body)?;
                b.listed(&media)?;
                medias.push((w, media));
            }
            let heads: Vec<_> = medias.iter().map(|(_, m)| to_probe(m)).collect();
            for ((w, media), kind) in medias.into_iter().zip(types(&heads)) {
                let kind = kind.unwrap_or_else(|| by_url(&media));
                b.media(&w.url, &w.folder, &media, kind, cancel)?;
            }
            // Durées des variantes non choisies : celles d'une playlist déjà lue, sinon lues dans
            // ce qui reste du budget (texte non gardé).
            others.retain(|(u, ranks)| match read.get(u) {
                Some(&d) => {
                    for &i in ranks {
                        variants[i].duration_s = d;
                    }
                    false
                }
                None => !wanted_at.contains_key(u),
            });
            others.truncate(limits.media_playlists.saturating_sub(urls.len()));
            let urls: Vec<Url> = others.iter().map(|(u, _)| u.clone()).collect();
            if !urls.is_empty() {
                let got = fetch_all(client, &urls, &used, limits.text_bytes, cancel)?;
                for ((_, ranks), got) in others.iter().zip(got) {
                    if let Ok((_, _, m)) = parsed(got) {
                        let d = duration(&m);
                        for &i in ranks {
                            variants[i].duration_s = d;
                        }
                    }
                }
            }
        }
    }
    let pages = b.rewritten(&playlists, cancel)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(master));
    }
    Ok(CopyPlan {
        format: ManifestKind::Hls,
        absent: b.absents(),
        items: b.items,
        pages,
        choice: TableChoice::Hls(choice.clone()),
        remote: b.remote,
        estimate_bytes,
        live: b.live,
        origin: master.clone(),
        missing: b.missing.list,
        missing_more: b.missing.more,
        variants,
        uncopiable: Vec::new(),
        reps: Vec::new(),
        online: 0,
        xlinks: 0,
        at: None,
    })
}

/// Type des segments d'une playlist d'après l'adresse du premier ; à défaut, du TS.
fn by_url(media: &MediaPlaylist) -> Media {
    let first = media.segments.first().and_then(|s| s.uri.url().ok());
    first.and_then(|u| Media::of_url(&u)).unwrap_or(Media::Ts)
}

/// Genre d'un manifeste reconnu à sa tête ([`manifest_kind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestKind {
    Hls,
    Dash,
}

/// Genre du manifeste dont `head` est la tête (ses premiers octets), s'il en est un : une seule
/// règle pour le téléchargement d'une ressource (moteur, refus d'une playlist) et la copie
/// (corps de segment refusé) : BOM UTF-8 et blancs ASCII de tête ignorés, puis `#EXTM3U` (HLS) ;
/// sinon un MPD reconnu par sa racine, la règle du lecteur DASH (`ma_dash::is_mpd` : préfixe
/// d'espace de noms, UTF-16 avec BOM, commentaires de tête ; R5).
#[must_use]
pub fn manifest_kind(head: &[u8]) -> Option<ManifestKind> {
    let b = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    let t = b.trim_ascii_start();
    if t.starts_with(b"#EXTM3U") {
        Some(ManifestKind::Hls)
    } else if ma_dash::is_mpd(head) {
        Some(ManifestKind::Dash)
    } else {
        None
    }
}

/// Tête d'une playlist HLS ou d'un MPD.
fn is_manifest(head: &[u8]) -> bool {
    manifest_kind(head).is_some()
}

/// Tête d'un fichier partiel (`SNIFF_BYTES` octets au plus), par le descripteur qui le tient
/// verrouillé : sur SMB, le verrou interdit toute lecture par un autre.
///
/// # Errors
/// Lecture impossible : le contenu n'est pas jugé, le fichier est à refuser.
pub fn head_of(file: &File) -> std::io::Result<Vec<u8>> {
    let mut head = vec![0; SNIFF_BYTES];
    let mut len = 0;
    while len < head.len() {
        match file.read_at(&mut head[len..], len as u64) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    head.truncate(len);
    Ok(head)
}

/// Nom neuf d'un fichier partiel (copie, téléchargement simple) : propre à l'application et à cet
/// appel, caché, reconnu par [`orphan_pid`] après un arrêt brutal.
fn part_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{PART_PREFIX}{}-{nanos:x}-{}-0{PART_SUFFIX}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Noms essayés au plus par [`create_part`].
const CREATE_ATTEMPTS: u32 = 64;

/// Crée dans `dir` le fichier partiel d'une copie ou d'un téléchargement simple, en exclusif
/// (jamais un fichier existant, jamais à travers un lien), et le verrouille : à garder ouvert
/// jusqu'à ce qu'il ait son nom final ou soit supprimé, car un balayage ([`sweep_dead_parts`]) ne
/// prend que ce qui n'est pas verrouillé. Un système de fichiers sans verrou n'empêche rien :
/// aucun balayage n'y obtient de verrou, donc n'y supprime rien.
///
/// # Errors
/// Création impossible, ou aucun nom libre après `CREATE_ATTEMPTS` essais.
pub fn create_part(dir: &Path) -> std::io::Result<(PathBuf, File)> {
    for _ in 0..CREATE_ATTEMPTS {
        let path = dir.join(part_name());
        let file = match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        match file.try_lock() {
            Ok(()) if same_file(&path, &file) => return Ok((path, file)),
            Err(TryLockError::Error(_)) => return Ok((path, file)),
            // Pris par un balayage entre la création et le verrou : il le supprime.
            Ok(()) | Err(TryLockError::WouldBlock) => {}
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Vrai si `path` désigne encore `file` (même inœud, jamais à travers un lien).
fn same_file(path: &Path, file: &File) -> bool {
    match (std::fs::symlink_metadata(path), file.metadata()) {
        (Ok(a), Ok(b)) => a.is_file() && a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Début du nom de tout fichier partiel ([`part_name`]).
const PART_PREFIX: &str = ".media-analyzer-copy-";
/// Âge au-delà duquel le `.part` d'un autre processus est abandonné (numéro de processus
/// réutilisé).
const ORPHAN_AGE: Duration = Duration::from_hours(24);
/// Entrées de la racine examinées au plus par [`sweep_orphan_parts`].
const MAX_SWEPT_ENTRIES: usize = 100_000;

/// Processus `pid` du nom d'un `.part` de copie
/// (`.media-analyzer-copy-<pid>-<nanos>-<n>-<i>.part`) ; `None` pour tout autre nom.
fn orphan_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(PART_PREFIX)?.strip_suffix(PART_SUFFIX)?;
    let mut f = rest.split('-');
    let (pid, nanos, n, i) = (f.next()?, f.next()?, f.next()?, f.next()?);
    let dec = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ok = f.next().is_none()
        && dec(n)
        && dec(i)
        && !nanos.is_empty()
        && nanos.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok || !dec(pid) {
        return None;
    }
    pid.parse().ok()
}

/// Processus vivant (`/proc/<pid>`, Linux seul comme les paquets) ; dans le doute (autre système,
/// `/proc` absent ou illisible), supposé vivant.
fn alive(pid: u32) -> bool {
    let absent = |p: String| {
        std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    cfg!(not(target_os = "linux"))
        || absent("/proc/self".to_owned())
        || !absent(format!("/proc/{pid}"))
}

/// Vrai si le `.part` de nom `name`, écrit en dernier à `modified`, est abandonné : d'un processus
/// disparu, ou d'un autre processus que celui-ci et plus vieux que `max_age` (`None` : l'âge ne décide
/// pas).
fn abandoned(name: &str, modified: Option<SystemTime>, max_age: Option<Duration>) -> bool {
    let Some(pid) = orphan_pid(name).filter(|&pid| pid != std::process::id()) else {
        return false;
    };
    let age = modified.and_then(|t| SystemTime::now().duration_since(t).ok());
    let old = max_age.is_some_and(|max| age.is_some_and(|a| a > max));
    old || !alive(pid)
}

/// Revue N1 (Ruling 38 de M8c) : retire, à la racine de la copie `dir` (sans récursion), les `.part`
/// laissés par une copie interrompue (arrêt brutal) : ceux d'un processus qui n'est plus
/// vivant, ou d'un autre processus et vieux de plus de 24 h. Ceux du processus courant (copie
/// simultanée) ne sont jamais touchés, ni aucun fichier verrouillé ; un lien ou autre chose qu'un
/// fichier ordinaire est ignoré, jamais suivi. Au plus [`MAX_SWEPT_ENTRIES`] entrées examinées ; toute erreur est
/// ignorée. Place rendue au budget : aucune (fichiers hors du compte de la copie).
fn sweep_orphan_parts(dir: &CopyDir) {
    dir.sweep(Some(ORPHAN_AGE), false);
}

/// Au lancement de l'application (`NET.DL.01`, décision du porteur du 2026-12-26) : comme
/// au départ d'une copie, retire de `dir` (sans récursion) les fichiers partiels de l'application,
/// mais seulement ceux d'un processus disparu : l'âge ne décide pas. Un processus vivant au numéro
/// du nom est peut-être une autre instance qui télécharge : son fichier est gardé. Celui d'une
/// instance d'un autre poste ou d'un conteneur, que `/proc` ne montre pas, est verrouillé.
pub fn sweep_dead_parts(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.take(MAX_SWEPT_ENTRIES).flatten() {
        let name = entry.file_name();
        // `DirEntry::metadata` ne suit pas les liens.
        if name.to_str().is_some_and(|n| abandoned(n, None, None))
            && entry.metadata().is_ok_and(|m| m.is_file())
        {
            remove_free(&entry.path());
        }
    }
}

/// Supprime `path` si aucun processus ne le tient ([`create_part`]) : verrou obtenu, et le nom
/// désigne toujours le fichier verrouillé. Verrou refusé, ou que le système de fichiers ne sait pas
/// donner : gardé. Ouvert aussi en écriture : NFS ne donne pas de verrou exclusif à une lecture, et
/// l'ouverture ne reste pas bloquée sur un tube mis à la place du fichier.
fn remove_free(path: &Path) {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(path) else {
        return;
    };
    if file.try_lock().is_ok() && same_file(path, &file) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn manifests_are_sniffed() {
        assert!(is_manifest(b"#EXTM3U\n"));
        assert!(is_manifest(b"\xEF\xBB\xBF  #EXTM3U\n"));
        // Règle du lecteur DASH (R5) : racine `MPD` de l'espace DASH, préfixée ou non.
        assert!(is_manifest(
            b"<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">"
        ));
        assert!(is_manifest(
            b"<d:MPD xmlns:d=\"urn:mpeg:dash:schema:mpd:2011\">"
        ));
        assert!(!is_manifest(
            b"<?xml version=\"1.0\"?>\n<!-- <MPD> --><svg/>"
        ));
        assert!(!is_manifest(&[0x47, 0x40, 0x00, 0x10]));
        assert!(!is_manifest(b"\0\0\0\x18ftypiso6"));
    }

    /// Revue N1 (Ruling 38 de M8c) : au départ d'une copie, les `.part` d'une copie morte sont
    /// retirés de la racine de la destination ; ceux du processus courant, ceux d'un processus
    /// vivant récents, et tout lien au nom d'un `.part`, sont gardés.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn orphan_parts_swept() {
        let dest = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - Duration::from_hours(25);
        let make = |name: &str, aged: bool| {
            let p = dest.path().join(name);
            let f = File::create(&p).unwrap();
            if aged {
                f.set_modified(old).unwrap();
            }
            p
        };
        // Aucun processus n'a ce numéro (au-delà de `pid_max`).
        let dead = 999_999_999u32;
        let me = std::process::id();
        let dead_old = make(&format!(".media-analyzer-copy-{dead}-1a2b-0-3.part"), true);
        let dead_new = make(&format!(".media-analyzer-copy-{dead}-1a2b-1-0.part"), false);
        let mine_old = make(&format!(".media-analyzer-copy-{me}-1a2b-0-0.part"), true);
        let mine_new = make(&format!(".media-analyzer-copy-{me}-1a2b-1-1.part"), false);
        // `init` (1) est toujours vivant : gardé s'il est récent, retiré au-delà de 24 h.
        let alive_new = make(".media-analyzer-copy-1-1a2b-0-0.part", false);
        let alive_old = make(".media-analyzer-copy-1-1a2b-0-1.part", true);
        // Noms hors du motif : jamais touchés.
        let other = make(".media-analyzer-copy-x-1a2b-0-0.part", true);
        let user = make("film.ts.part", true);
        // Lien symbolique au nom d'un `.part` mort : gardé, sa cible intacte.
        let target = outside.path().join("cible");
        std::fs::write(&target, b"garde").unwrap();
        let link = dest
            .path()
            .join(format!(".media-analyzer-copy-{dead}-1a2b-2-0.part"));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // Un dossier au nom d'un `.part` mort : gardé, et jamais parcouru.
        let dir = dest
            .path()
            .join(format!(".media-analyzer-copy-{dead}-1a2b-3-0.part"));
        std::fs::create_dir(&dir).unwrap();
        let inner = dir.join(format!(".media-analyzer-copy-{dead}-1a2b-4-0.part"));
        File::create(&inner).unwrap().set_modified(old).unwrap();

        sweep_orphan_parts(&CopyDir::open(dest.path()).unwrap());

        assert!(!dead_old.exists() && !dead_new.exists());
        assert!(!alive_old.exists());
        for kept in [&mine_old, &mine_new, &alive_new, &other, &user, &inner] {
            assert!(kept.exists(), "{}", kept.display());
        }
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read(&target).unwrap(), b"garde");
    }

    /// Au lancement de l'application (décision du porteur, 2026-12-26) : seul le partiel d'un
    /// processus disparu est retiré ; un numéro réutilisé par un processus vivant garde le sien, si
    /// vieux soit-il. Nom rendu par [`part_name`] reconnu, propre à chaque appel.
    #[ma_trace::covers("NET.DL.01")]
    #[test]
    fn dead_parts_swept_at_launch() {
        let dest = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - Duration::from_hours(48);
        let make = |name: &str| {
            let p = dest.path().join(name);
            File::create(&p).unwrap().set_modified(old).unwrap();
            p
        };
        let me = std::process::id();
        let mine = part_name();
        assert_eq!(orphan_pid(&mine), Some(me));
        assert_ne!(mine, part_name());
        let mine = make(&mine);
        let reused = make(".media-analyzer-copy-1-1a2b-0-1.part");
        let user = make("film.ts.part");
        let dead = make(".media-analyzer-copy-999999999-1a2b-0-0.part");
        sweep_dead_parts(dest.path());
        assert!(!dead.exists());
        assert!(mine.exists() && reused.exists() && user.exists());
        // Dossier absent ou illisible : rien, sans erreur.
        sweep_dead_parts(&dest.path().join("absent"));
        sweep_dead_parts(&user);
    }

    /// Tâche 17, Important 1 : `/proc` ne dit rien d'une instance d'un autre poste ou d'un conteneur.
    /// Un partiel verrouillé est gardé, même au numéro d'un processus absent, même vieux ; son
    /// verrou rendu, il est retiré.
    #[ma_trace::covers("NET.DL.01", "NET.DL.02")]
    #[test]
    fn locked_parts_are_kept() {
        let dest = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - Duration::from_hours(48);
        let held = |pid: u32| {
            let p = dest
                .path()
                .join(format!("{PART_PREFIX}{pid}-1a2b-0-0.part"));
            let f = File::create(&p).unwrap();
            f.set_modified(old).unwrap();
            f.try_lock().unwrap();
            (p, f)
        };
        let (dead, dead_lock) = held(999_999_999);
        let (alive, alive_lock) = held(1);
        sweep_dead_parts(dest.path());
        sweep_orphan_parts(&CopyDir::open(dest.path()).unwrap());
        assert!(dead.exists() && alive.exists());
        drop((dead_lock, alive_lock));
        sweep_dead_parts(dest.path());
        assert!(!dead.exists() && alive.exists());
        sweep_orphan_parts(&CopyDir::open(dest.path()).unwrap());
        assert!(!alive.exists());
    }

    /// Revue finale I-2 : la construction de la table du plan (20 000 segments) s'arrête à
    /// l'annulation, en moins de 500 ms.
    #[test]
    fn plan_table_build_cancels_quickly() {
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
        for k in 0..20_000 {
            text.push_str("#EXTINF:1,\n");
            text.push_str(&k.to_string());
            text.push_str(".ts\n");
        }
        let base = u("http://h.test/a/index.m3u8");
        let Ok((Playlist::Media(m), _)) = ma_hls::parse(&text, &base) else {
            panic!("playlist média");
        };
        let folder = |cancel: bool| {
            let mut b = Builder::new(PlanLimits::default(), Names::new());
            let r = b.media(&base, "", &m, Media::Ts, &AtomicBool::new(cancel));
            (b, r)
        };
        let t0 = std::time::Instant::now();
        let r = folder(true).1;
        assert!(matches!(r, Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled));
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
        // Sans annulation : la table est faite, chaque nom retrouvé par l'index.
        let (b, r) = folder(false);
        r.unwrap();
        assert_eq!(b.items.len(), 20_000);
        for i in [0, 1, 9_999, 19_999] {
            assert_eq!(b.at[&b.items[i].name], i);
        }
    }

    /// Revue S15 : une réécriture très longue s'arrête moins de 500 ms après l'annulation
    /// (attente d'état : l'annulation est levée par la réécriture elle-même).
    #[test]
    fn huge_rewrite_cancels_quickly() {
        let text = "#EXT-X-FOO:URI=\"a\"\nseg.ts\n".repeat(1_000_000);
        let base = u("http://h.test/a/index.m3u8");
        let cancel = AtomicBool::new(false);
        let mut at = None;
        let mut calls = 0u32;
        let mut room = u64::MAX;
        let r = map_uris(&text, &mut room, &cancel, &base, |w, _, _| {
            calls += 1;
            if calls == 10_000 {
                cancel.store(true, Ordering::SeqCst);
                at = Some(std::time::Instant::now());
            }
            Some(format!("http://h.test/a/{w}"))
        });
        let at = at.expect("annulation levée");
        assert!(
            at.elapsed() < Duration::from_millis(500),
            "{:?}",
            at.elapsed()
        );
        assert!(
            matches!(r, Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled),
            "{:?}",
            r.as_ref().map(|_| ())
        );
        // Plus de `MAX_URI_SPANS` URI sur une ligne : hors budget, sans rien construire.
        let line = format!("#EXT-X-FOO:{}\n", "URI=\"a\",".repeat(MAX_URI_SPANS + 1));
        let mut room = u64::MAX;
        let r = map_uris(
            &line,
            &mut room,
            &AtomicBool::new(false),
            &base,
            |_, _, _| Some(String::new()),
        );
        assert!(matches!(r, Err(CopyError::ManifestBudget { .. })));
        // Le budget est décompté avant chaque ajout.
        let mut room = 10;
        let r = map_uris(
            "a\n",
            &mut room,
            &AtomicBool::new(false),
            &base,
            |_, _, _| Some("x".repeat(100)),
        );
        assert!(matches!(r, Err(CopyError::ManifestBudget { .. })));
    }
}
