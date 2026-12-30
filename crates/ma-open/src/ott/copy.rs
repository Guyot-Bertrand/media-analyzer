//! Copie locale d'un contenu OTT (M8c, `NET.DL.02` ; réutilisée par M8d pour DASH, `NET.DL.03`) :
//! playlists et segments rapatriés sous `<destination>/<hôte>/<chemin du serveur>`, pour que les
//! URI relatives restent valables.
//!
//! - **Plan** ([`plan_hls`]) : le maître et les playlists médias choisies (variantes, rendus
//!   audio des groupes de ces variantes, playlists I-frame), lus une fois en parallèle
//!   ([`super::NET_CONNECTIONS`] requêtes au plus) ; chaque ressource une fois (une ressource lue
//!   par plages, `EXT-X-BYTERANGE`, est téléchargée entière) ; les URI de clé
//!   (`EXT-X-KEY`, `EXT-X-SESSION-KEY`) ne sont jamais téléchargées. Budget de lecture du
//!   manifeste (Ruling 14, comme [`super::open_manifest`]) : au plus [`MAX_MEDIA_PLAYLISTS`]
//!   playlists choisies, [`MAX_MANIFEST_TEXT_BYTES`] octets de texte et
//!   [`MAX_MANIFEST_SEGMENTS`] segments, et deux fois [`MAX_MANIFEST_TEXT_BYTES`] octets de
//!   playlists réécrites, construites de gauche à droite et décomptées avant chaque ajout, au
//!   plus [`MAX_URI_SPANS`] URI par ligne ; taille du plan (URL et chemin local de chaque
//!   ressource) au plus deux fois [`MAX_MANIFEST_TEXT_BYTES`] octets, au plus [`MAX_PLAN_DIRS`]
//!   dossiers distincts (bornes injectables : [`plan_hls_with`]) ; au-delà,
//!   [`CopyError::ManifestBudget`]. Les playlists
//!   des variantes non choisies sont lues ensuite, dans ce qui reste du budget, pour leur durée
//!   seule (0 : inconnue). Absents : [`MAX_MISSING_LISTED`] listés au plus, les suivants
//!   comptés (`missing_more`) ; annulation observée dans les boucles du plan.
//! - **Plan d'un MPD** ([`plan_dash`]) : le MPD, lu une fois ; Representations choisies, segments
//!   disponibles à l'heure du plan pour un direct (heure gardée avec l'origine, [`CopyOrigin::at`] :
//!   la copie rouverte garde ses fenêtres) ; un MPD d'un autre encodage est réécrit en UTF-8, son
//!   original gardé octet pour octet. Le MPD réécrit est relu : Representations encore lues sur le
//!   serveur comptées ([`CopyPlan::online`]), `xlink:href` comptés, jamais suivis.
//! - **Nom local** ([`safe_rel`]) : `<hôte[:port]>/<segments décodés>` ; une URL à requête reçoit
//!   un nom distinct et déterministe (`<nom>~<empreinte de la requête>.<ext>`) ; au plus
//!   [`MAX_REL_DEPTH`] segments de chemin sous l'hôte (au-delà : refusée) : deux ressources
//!   qui ne diffèrent que par la requête ne sont jamais confondues. Deux URL qui donneraient
//!   malgré tout le même nom : la seconde est absente ([`MissingReason::NameCollision`]) et sa
//!   ligne reste distante. Un segment de chemin qui se terminerait par un suffixe que la copie
//!   dérive (`.part`, `.orig`, [`ORIGIN_SUFFIX`]) reçoit un `~` en plus : aucun fichier dérivé
//!   ne désigne une ressource copiée.
//! - **Réécriture** ([`rewrite_playlist`]) : une URI relative dont la résolution locale (depuis
//!   le dossier de la playlist copiée) désigne la même ressource que sa résolution distante est
//!   gardée telle quelle ; une URI absolue, d'un autre hôte, ou à chemin absolu devient un chemin
//!   relatif vers `<hôte>/…` ; une URI qui reste distante (clé, données de session, LL-HLS)
//!   devient absolue. Dans une copie, une URI qui ne désigne pas une ressource du plan (variante
//!   non choisie, playlist illisible, nom confondu) devient absolue elle aussi : la copie ne
//!   désigne jamais un fichier local qu'elle n'a pas écrit (Ruling 29). Seule exception, un modèle
//!   de MPD partagé par plusieurs Representations : son texte est unique, il est local dès que l'une
//!   est copiée, et désigne pour les autres des fichiers absents, sous la destination. Seule l'URI change dans
//!   sa ligne : le nombre et l'ordre des lignes restent. La playlist d'origine est gardée en
//!   `<nom>.orig` quand elle change (et un `.orig` d'une copie précédente est retiré sinon).
//!   `SERVER-URI` (`EXT-X-CONTENT-STEERING`), `X-ASSET-URI` et `X-ASSET-LIST` (`EXT-X-DATERANGE`)
//!   restent distantes elles aussi. **MPD** ([`CopyPlan::format`]) : mêmes règles, à travers la
//!   chaîne des `BaseURL` et les modèles développés (module `mpd`) ; au plus
//!   [`ma_dash::MAX_URIS_PER_ELEMENT`] URI par élément, aucune borne par ligne.
//!   Une URI ou une ligne que d'autres lecteurs liraient autrement que nous (`FFmpeg` : « // », CR,
//!   NUL, « \ »…) est réécrite sous une forme sans équivoque, ou refusée (module `hls`).
//! - **Emplacement** : une playlist (ou un MPD) rangée dans un dossier que d'autres lecteurs
//!   coupent ou réduisent (« ? », « # », « \ »…), dans l'adresse ou la destination, fait refuser la
//!   copie ([`CopyError::Location`], module `place`), au plan ([`check_plan_location`] avec la
//!   destination) ou avant la première requête.
//! - **Refus** (Ruling 11 de M8a, point d'attention 7), par défaut : une URI de ressource
//!   copiée qui désigne un fichier local (`file:`, tout schéma autre que `http(s)`), une URI
//!   relative qui remonte au-dessus de la racine du serveur (`../../x.ts`), une URI qui ne se
//!   résout pas contre l'URL de sa playlist (`///etc/passwd`), ou plus longue que
//!   [`MAX_URI_BYTES`], n'est jamais téléchargée : elle est comptée absente et sa ligne reçoit
//!   [`REFUSED_URI`]. Une URI qui reste distante n'est refusée que si elle désigne un fichier
//!   (`file:`) ou ne se résout pas. Contrôle final avant écriture : chaque URI émise, résolue
//!   depuis l'emplacement `file://` de sa playlist copiée, ne désigne un fichier local que s'il
//!   est une ressource du plan sous la destination ; sinon, refusée. Aucun chemin local ne sort
//!   de la destination. Un sous-dossier de la destination qui est un lien n'est jamais traversé
//!   ([`MissingReason::Link`] ; pour le dossier du manifeste, échec de la copie, [`CopyError::Link`]).
//! - **Copie** ([`run_copy`]) : parallèle, chaque fichier écrit dans un `.part` propre à la copie,
//!   à la racine de la destination (créé en exclusif, jamais à travers un lien), par
//!   [`HttpClient::get_to`] (reprises, délais des réglages réseau) ; ses dossiers ne sont créés
//!   qu'une fois le fichier reçu, puis il est validé sans jamais remplacer un fichier existant :
//!   une ressource absente ou une copie annulée ne laisse ni fichier ni dossier. Un corps de
//!   segment ou d'init qui est une playlist ou un MPD est refusé ([`MissingReason::NotMedia`]).
//!   **Budget d'octets** commun à tous les fils ([`CopyBudget`] : place libre moins la marge,
//!   borne de l'espace de travail, réservation qui grandit au fil des écritures), compté par
//!   blocs du disque : chaque fichier compte [`DISK_BLOCK`] octets de plus que son corps, chaque
//!   dossier créé [`DISK_BLOCK`] ; chaque lecture est plafonnée au plus haut du budget et la copie
//!   s'arrête au-delà ([`CopyError::NoSpace`]), fichiers complets gardés. Un fichier présent (complet : il
//!   n'existe que par validation atomique) est sauté (reprise) s'il a la taille qu'annonce le
//!   serveur (`HEAD`), et remplacé sinon (seulement dans un dossier de l'application, [`CopyPlan::replace`] ;
//!   autrement, laissé et compté absent, [`MissingReason::Occupied`]) ; taille non donnée : gardé, et compté non vérifié ; une annulation garde les fichiers complets et supprime les `.part` ; un segment
//!   absent (4xx, échec après reprises, au-delà du plafond d'un segment) est noté et la copie
//!   continue. Les playlists (et leurs `.orig`), comptées dans le budget d'octets, sont écrites
//!   ensuite, puis, en dernier, l'origine
//!   `<manifeste local>.media-analyzer-origin` ([`write_origin`]) : une copie annulée n'en a pas.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::io::{Read, Write};
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ma_hls::{MediaPlaylist, Playlist, RenditionKind, Uri, tag_attributes};
use ma_io::NetErrorKind;
use ma_net::download::{Linked, link_new};
use ma_net::{HttpClient, MAX_TEXT_BYTES, NetError};
use url::Url;

mod dash;
pub mod dir;
mod hls;
mod mpd;
pub mod names;
pub mod open;
mod place;
pub mod table;

pub use dash::{CopyRep, DashCopyChoice, FileSizes, plan_dash, plan_dash_sized, plan_dash_with};

use super::{
    MAX_MANIFEST_SEGMENTS, MAX_MANIFEST_TEXT_BYTES, MAX_MEDIA_PLAYLISTS, MAX_SEGMENT_BYTES,
    MpdTime, NET_CONNECTIONS,
};

/// Passages au plus du contrôle final sur sa propre sortie ([`confine`]). Trois suffisent en HLS : le
/// premier juge chaque URI, le second ne remplace plus que des lignes entières (coupées ailleurs), le
/// dernier ne change rien. Un MPD n'en demande que deux (aucune coupe).
const MAX_CONFINE_PASSES: u32 = 4;

/// Suffixe du fichier d'origine : `<manifeste local>.media-analyzer-origin`.
pub const ORIGIN_SUFFIX: &str = ".media-analyzer-origin";

/// URI écrite à la place d'une URI refusée : un schéma qu'aucun résolveur n'ouvre (la ressource
/// est absente de la copie ; l'URI d'origine reste lisible dans `<nom>.orig`).
pub const REFUSED_URI: &str = "media-analyzer-refused:";

/// Suffixe d'un fichier en cours d'écriture.
const PART_SUFFIX: &str = ".part";
/// Noms essayés au plus pour garder une playlist de l'utilisateur (`set_aside`).
const MAX_ASIDE: u32 = 1000;
/// Suffixe de l'original d'une playlist réécrite.
const ORIG_SUFFIX: &str = ".orig";
/// Suffixes des fichiers que la copie dérive d'un nom local (`.part`, `.orig`, origine) : aucun
/// nom venu du serveur ne se termine ainsi (revue S12) ; un segment de chemin qui se
/// terminerait ainsi reçoit [`RESERVED_MARK`] en plus, de façon déterministe. Un fichier
/// dérivé ne peut donc jamais désigner (écraser, supprimer) une ressource copiée, ni une
/// ressource tenir lieu de fichier dérivé (origine plantée).
const RESERVED_SUFFIXES: &[&str] = &[PART_SUFFIX, ORIG_SUFFIX, ORIGIN_SUFFIX];
/// Marque ajoutée à un segment de chemin qui se terminerait par un suffixe réservé.
const RESERVED_MARK: char = '~';
/// Longueur maximale d'une URI d'une playlist copiée (telle qu'écrite, et une fois résolue),
/// en octets : au-delà, refusée (revue S14, la réécriture ne grossit pas sans borne).
pub const MAX_URI_BYTES: usize = 4 << 10;
/// Attributs `URI` au plus sur une ligne (une balise légitime en a un) : au-delà, la playlist
/// est hors du budget du manifeste ([`CopyError::ManifestBudget`], revue S15).
pub const MAX_URI_SPANS: usize = 64;
/// Absents listés au plus (revue S16) ; au-delà, comptés ([`CopyOutcome::missing_more`]),
/// jamais tus (Ruling 13).
pub const MAX_MISSING_LISTED: usize = 10_000;
/// Pas d'observation de l'annulation dans les boucles du plan (lignes, URI, segments).
const CANCEL_EVERY: u32 = 1024;
/// Octets au plus de l'URI d'origine gardés dans l'URL d'une URI refusée qui ne se résout pas.
const REFUSED_SHOWN_BYTES: usize = 256;
/// Longueur maximale d'un nom de fichier local, en octets (marge pour les suffixes).
const MAX_NAME_BYTES: usize = ma_net::download::MAX_NAME_BYTES;
/// Segments de chemin sous l'hôte, au plus, d'un nom local (revue finale I-1 : profondeur des
/// dossiers créés bornée) ; au-delà, l'URI est refusée.
pub const MAX_REL_DEPTH: usize = 32;
/// Dossiers distincts d'un plan, au plus (revue finale I-1) ; au-delà,
/// [`CopyError::ManifestBudget`].
pub const MAX_PLAN_DIRS: u64 = 100_000;
/// Bloc du disque compté par fichier écrit (en plus de son corps) et par dossier créé.
pub const DISK_BLOCK: u64 = 4096;
/// Écart à la permission du budget sous lequel une copie en demande davantage
/// ([`CopyBudget::allow`]) : plus grand qu'un bloc lu (64 Kio) par fil.
const GRANT_SLACK: u64 = 1 << 20;
/// Taille lue au plus d'un fichier d'origine.
const ORIGIN_MAX_BYTES: u64 = 4 << 10;
/// `HEAD` en échec d'affilée au-delà desquels un serveur n'est plus interrogé sur la taille des
/// fichiers déjà présents.
const MAX_HEAD_FAILURES: u32 = 3;
/// Octets lus en tête d'un segment pour reconnaître une playlist ou un MPD.
const SNIFF_BYTES: usize = 512;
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

/// Une ressource à copier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyItem {
    pub url: Url,
    /// Chemin relatif sous la destination : « `<hôte>/<chemin du serveur>` ».
    pub rel: PathBuf,
    /// Taille attendue, si connue (playlists écrites depuis le plan).
    pub expected_len: Option<u64>,
    pub kind: CopyKind,
    /// Ressource lue par plages (`EXT-X-BYTERANGE`) : téléchargée entière, sans le plafond d'un
    /// segment ([`MAX_SEGMENT_BYTES`]), dans le budget d'octets de la copie.
    pub ranged: bool,
}

/// Sorte d'une ressource copiée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    Manifest,
    Init,
    Segment,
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
#[derive(Debug, Clone, PartialEq)]
pub struct CopyPlan {
    /// Format des manifestes du plan ([`Self::rewrites`]) : choisit l'extracteur d'URI.
    pub format: ManifestKind,
    /// Ressources, chacune une fois (playlists comprises).
    pub items: Vec<CopyItem>,
    /// Playlists lues : (rel, texte à écrire, texte d'origine) ; les deux textes sont égaux
    /// quand rien n'est à réécrire (copie octet pour octet, sans `.orig`).
    pub rewrites: Vec<(PathBuf, String, String)>,
    /// Σ `BANDWIDTH` × durée / 8 des variantes (et playlists I-frame) choisies, en octets ; le
    /// débit déclaré d'une variante couvre ses rendus (RFC 8216 §4.3.4.2). 0 pour une playlist
    /// média seule (aucun débit déclaré) : le budget d'octets de [`run_copy`] borne alors la
    /// copie.
    pub estimate_bytes: u64,
    /// Une playlist copiée est en direct : instantané de ce qui est listé.
    pub live: bool,
    /// `rel` du manifeste local à ouvrir (copie du maître, ou de la playlist média demandée).
    pub manifest: PathBuf,
    /// URL demandée (origine).
    pub origin: Url,
    /// Ressources écartées dès le plan : URI refusées, playlists choisies illisibles, noms
    /// confondus ([`MAX_MISSING_LISTED`] au plus).
    pub missing: Vec<Missing>,
    /// Ressources écartées au-delà de [`MAX_MISSING_LISTED`] : comptées, non listées.
    pub missing_more: u64,
    /// Variantes du maître, choisies ou non (une seule, rang 0, pour une playlist média).
    pub variants: Vec<CopyVariant>,
    /// Representations du MPD, choisies ou non (vide pour HLS).
    pub reps: Vec<CopyRep>,
    /// Representations choisies que la copie lira encore sur le serveur, en tout ou partie : une
    /// adresse y reste distante. La copie n'est pas entièrement hors ligne.
    pub online: u32,
    /// Éléments `xlink:href` du MPD : ni résolus ni copiés.
    pub xlinks: u32,
    /// Octets reçus des manifestes copiés dans un autre encodage que le leur (MPD d'un autre
    /// encodage, playlist qui n'est pas en UTF-8), par nom local : ceux de leur `.orig`.
    pub raw: HashMap<PathBuf, Vec<u8>>,
    /// Heure de la fenêtre d'un MPD en direct ; `None` pour tout autre plan.
    pub at: Option<MpdTime>,
    /// La destination est un dossier de l'application (espace de travail) : un fichier périmé y est
    /// remplacé ou retiré. Faux (défaut) : il peut être à l'utilisateur ; une ressource est laissée
    /// ([`MissingReason::Occupied`]), une playlist aussi ([`CopyError::Occupied`]) ou, là où une copie
    /// est finie, gardée sous un autre nom (`<nom>.old-1`). À poser par l'appelant.
    pub replace: bool,
}

impl CopyPlan {
    /// Le manifeste local ([`Self::manifest`]) sera réécrit par la copie (texte à écrire
    /// différent du texte reçu) : il n'est pas copié octet pour octet.
    #[must_use]
    pub fn manifest_rewritten(&self) -> bool {
        self.raw.contains_key(&self.manifest)
            || self
                .rewrites
                .iter()
                .any(|(rel, text, orig)| *rel == self.manifest && text != orig)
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

/// Origine d'une copie, lue à côté de son manifeste local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOrigin {
    pub url: Url,
    pub live: bool,
    /// Heure de la copie d'un MPD en direct : celle de ses fenêtres ([`CopyPlan::at`]).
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
    /// Manifeste local (chemin complet).
    pub manifest: PathBuf,
    /// Ressources absentes de la copie, avec leur raison : celles du plan d'abord, puis celles
    /// de la copie dans l'ordre du plan ([`MAX_MISSING_LISTED`] au plus).
    pub missing: Vec<Missing>,
    /// Ressources absentes au-delà de [`MAX_MISSING_LISTED`] : comptées, non listées.
    pub missing_more: u64,
    pub live: bool,
    /// Representations encore lues sur le serveur ([`CopyPlan::online`]).
    pub online: u32,
    /// Fichiers d'une copie précédente repris : leur taille avait changé sur le serveur.
    pub replaced: u32,
    /// Fichiers d'une copie précédente gardés sans que le serveur ait donné leur taille : rien ne dit
    /// qu'ils sont encore ceux du serveur.
    pub unverified: u32,
}

/// Raison d'une ressource absente de la copie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingReason {
    /// URI refusée (fichier local, chemin hors de la destination).
    Refused,
    /// Échec réseau (statut, délai…) après les reprises.
    Unreachable(NetErrorKind),
    /// Ressource au-delà du plafond d'un segment (`limit` octets).
    TooLarge { limit: u64 },
    /// Corps d'un segment ou d'un init qui est une playlist ou un MPD.
    NotMedia,
    /// Même nom local qu'une autre ressource (URL différente).
    NameCollision,
    /// Écriture locale impossible.
    Unwritable,
    /// Rien n'est écrit : `path`, sous la destination, est un lien symbolique, que la copie ne suit
    /// pas ; `outside` : il mène hors de la destination.
    Link { path: PathBuf, outside: bool },
    /// Rien n'est écrit : `path` existe déjà (dossier, ou fichier qui n'est pas sûrement celui d'une
    /// copie précédente) et n'est pas remplacé.
    Occupied { path: PathBuf },
    /// Playlist illisible (pas une playlist média HLS).
    Unreadable,
}

impl MissingReason {
    /// L'emplacement local lui-même est en cause : ce qui s'y trouve n'est pas de la copie, aucun
    /// manifeste ne doit le désigner.
    fn bars_place(&self) -> bool {
        matches!(
            self,
            Self::Unwritable | Self::Link { .. } | Self::Occupied { .. }
        )
    }
}

/// Ressource absente de la copie et sa raison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub url: Url,
    pub reason: MissingReason,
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
        if !self.seen.insert(fnv1a(url.as_str())) {
            return;
        }
        if self.list.len() < MAX_MISSING_LISTED {
            self.list.push(Missing { url, reason });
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
    /// dossiers, [`MAX_URI_SPANS`] URI sur une ligne) ; `cause` dit laquelle, `master` si le
    /// manifeste est un maître (des variantes peuvent être écartées).
    ManifestBudget {
        cause: BudgetCause,
        master: bool,
    },
    /// MPD ou playlist HLS (maître, variante, rendu) qui serait rangé à un endroit que des lecteurs
    /// lisent autrement que le disque : ses URI relatives y sortiraient de la destination.
    /// `destination` : la cause est dans le dossier choisi (un autre convient) ; sinon dans
    /// l'adresse du manifeste.
    /// `url` : le manifeste en cause, tel que demandé.
    Location {
        cause: LocationCause,
        destination: bool,
        url: PlaylistUrl,
    },
    /// Le manifeste irait derrière `path`, un lien symbolique sous la destination ; mêmes champs
    /// que [`MissingReason::Link`].
    Link {
        path: PathBuf,
        outside: bool,
    },
    /// Le manifeste, une playlist ou un `.orig` irait à la place de `path`, déjà là et peut-être à
    /// l'utilisateur ; `folder` : c'est un dossier (celui de segments servis sous le même nom, par
    /// exemple).
    Occupied {
        path: PathBuf,
        folder: bool,
    },
}

/// URL d'un manifeste citée par une erreur : telle que demandée, identifiants (`user:pass@`)
/// compris ; masqués dans sa forme de journal (`Debug`), comme ceux de [`NetError`].
#[derive(Clone, PartialEq, Eq)]
pub struct PlaylistUrl(pub Url);

impl std::fmt::Debug for PlaylistUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&ma_core::mask_userinfo(self.0.as_str()))
    }
}

/// Ce qui, dans le chemin d'un manifeste copié, change de sens d'un lecteur à l'autre
/// ([`CopyError::Location`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationCause {
    /// Caractère hors de la liste admise : « ? », « # » (le chemin y est coupé), « & » (relu comme
    /// du XML) dans l'adresse d'un MPD ; dans la destination, « & » suivi d'un « ; », ou seul dans
    /// un dossier qui sans lui serait vide, « . » ou « .. »…
    Character(char),
    /// MPD : identifiant de modèle (`$RepresentationID$`…), substitué dans tout le chemin (`FFmpeg`).
    Identifier,
    /// Dossier qui se lit « . » ou « .. » une fois décodé (`%2e%2e`).
    Dots,
}

/// Destination d'une copie, résolue une fois : liens suivis, « .. » réduits. C'est sous ce chemin
/// que [`run_copy`] écrit et rend son manifeste ([`CopyOutcome::manifest`]), et lui que juge
/// [`check_mpd_location`] : un lien suivi de « .. » se lit alors de même par tout lecteur.
///
/// # Errors
/// Dossier courant introuvable (`dest` relatif), ou début de chemin illisible.
pub fn resolve_destination(dest: &Path) -> std::io::Result<PathBuf> {
    place::resolved(dest)
}

/// Vérifie que le MPD demandé en `url` peut être rangé en `manifest` ([`CopyPlan::manifest`]) sous
/// `dest` : à appeler dès le plan, avant tout téléchargement ; [`run_copy`] le refait avant sa première requête.
/// `dest` est jugé résolu ([`resolve_destination`]).
///
/// # Errors
/// [`CopyError::Location`] ; [`CopyError::Io`] si `dest` ne peut pas être résolu.
pub fn check_mpd_location(manifest: &Path, dest: &Path, url: &Url) -> Result<(), CopyError> {
    let root = place::resolved(dest).map_err(CopyError::Io)?;
    mpd::check_location(manifest, Some(&root), url)
}

/// Vérifie que les manifestes de `plan` peuvent être rangés sous `dest` : à appeler dès le plan,
/// avant tout téléchargement ([`run_copy`] le refait).
///
/// # Errors
/// [`CopyError::Location`] ; [`CopyError::Io`] si `dest` ne peut pas être résolu.
pub fn check_plan_location(plan: &CopyPlan, dest: &Path) -> Result<(), CopyError> {
    check_locations(plan, &place::resolved(dest).map_err(CopyError::Io)?)
}

/// Vérifie l'emplacement, sous la destination résolue `root`, du MPD ou de chaque playlist de
/// `plan` (maître, variantes, rendus) : les URI relatives de chacune partent de son dossier.
fn check_locations(plan: &CopyPlan, root: &Path) -> Result<(), CopyError> {
    if plan.format == ManifestKind::Dash {
        return mpd::check_location(&plan.manifest, Some(root), &plan.origin);
    }
    let listed = || plan.items.iter().filter(|i| i.kind == CopyKind::Manifest);
    let urls: HashMap<&Path, &Url> = listed().map(|i| (i.rel.as_path(), &i.url)).collect();
    listed()
        .map(|i| i.rel.as_path())
        .chain(plan.rewrites.iter().map(|(rel, _, _)| rel.as_path()))
        .chain([plan.manifest.as_path()])
        .try_for_each(|rel| {
            let url = urls.get(rel).copied().unwrap_or(&plan.origin);
            place::check(ManifestKind::Hls, rel, Some(root), url)
        })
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

/// URL sans fragment (le fragment ne désigne pas une autre ressource).
fn same_resource(a: &Url, b: &Url) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    a.set_fragment(None);
    b.set_fragment(None);
    a == b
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

/// Nom local d'un segment de chemin (décodé), s'il est sûr.
fn safe_name(encoded: &str) -> Option<String> {
    let d = percent_decode(encoded)?;
    let bad = d.is_empty()
        || d == "."
        || d == ".."
        || d.len() > MAX_NAME_BYTES
        || d.contains(['/', '\0']);
    (!bad).then_some(d)
}

/// Empreinte FNV-1a 64 bits (noms locaux déterministes d'une URL à requête).
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Segment d'un chemin relatif : (nom local décodé, forme écrite dans une URI).
type Seg = (String, String);

/// Hôte (et port s'il est explicite) d'une URL, sans identifiants : 1er dossier de la copie.
fn host_seg(url: &Url) -> Option<Seg> {
    let host = url.host_str().filter(|h| !h.is_empty())?;
    let name = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    if name == "." || name == ".." || name.contains(['/', '\0']) {
        return None;
    }
    let written = name.replace('[', "%5B").replace(']', "%5D");
    Some((name, written))
}

/// Dernier segment (écrit) d'une URL à requête : `<nom>~<empreinte>.<ext>`.
fn with_query(last: &str, query: &str) -> String {
    let tag = format!("~{:016x}", fnv1a(query));
    match last.rfind('.') {
        Some(i) if i > 0 && i + 1 < last.len() => format!("{}{tag}{}", &last[..i], &last[i..]),
        _ => format!("{last}{tag}"),
    }
}

/// Vrai si `name` se termine par un suffixe que la copie se réserve ([`RESERVED_SUFFIXES`]), à la
/// casse et aux points ou espaces de fin près : certains systèmes de fichiers n'en tiennent pas
/// compte.
fn reserved(name: &str) -> bool {
    let name = name.trim_end_matches(['.', ' ']).as_bytes();
    RESERVED_SUFFIXES.iter().any(|x| {
        name.len()
            .checked_sub(x.len())
            .is_some_and(|i| name[i..].eq_ignore_ascii_case(x.as_bytes()))
    })
}

/// Segments de `<hôte>/<chemin>` d'une URL `http(s)` dont chaque segment est sûr ; une requête
/// (non vide) entre dans le nom du dernier segment ; un segment qui se terminerait par un
/// suffixe réservé ([`RESERVED_SUFFIXES`]) reçoit [`RESERVED_MARK`].
fn rel_segs(url: &Url) -> Option<Vec<Seg>> {
    if !web(url) {
        return None;
    }
    let mut out = vec![host_seg(url)?];
    let segs: Vec<&str> = url.path_segments()?.collect();
    let n = segs.len();
    if n > MAX_REL_DEPTH {
        return None;
    }
    for (i, s) in segs.into_iter().enumerate() {
        let written = match url.query() {
            Some(q) if i + 1 == n && !q.is_empty() && !s.is_empty() => with_query(s, q),
            _ => s.to_string(),
        };
        let mut name = safe_name(&written)?;
        let mut written = written;
        if reserved(&name) {
            name.push(RESERVED_MARK);
            written.push(RESERVED_MARK);
        }
        out.push((name, written));
    }
    (out.len() >= 2).then_some(out)
}

/// Vrai pour une URL `http(s)` à segment de chemin vide (`v//i.mp4`), sans autre raison d'être
/// refusée : elle n'a pas de nom local qui lui soit propre, elle reste distante.
fn remote_only(url: &Url) -> bool {
    let Some(segs) = url.path_segments() else {
        return false;
    };
    let segs: Vec<&str> = segs.collect();
    let kept: Vec<&str> = segs.iter().copied().filter(|s| !s.is_empty()).collect();
    if kept.len() == segs.len() || segs.last().is_some_and(|s| s.is_empty()) {
        return false;
    }
    let mut whole = url.clone();
    whole.set_path(&kept.join("/"));
    rel_segs(&whole).is_some()
}

/// Chemin relatif sous la destination (`<hôte>/<chemin du serveur>`, segments décodés ; nom
/// distinct pour une URL à requête) d'une URL `http(s)` ; `None` pour tout chemin qui sortirait
/// de la destination (« .. », « / » décodé, segment vide), plus profond que [`MAX_REL_DEPTH`]
/// segments, ou qui désignerait un fichier local (`file:`, autre schéma).
#[must_use]
pub fn safe_rel(url: &Url) -> Option<PathBuf> {
    rel_segs(url).map(|s| s.iter().map(|(n, _)| n.as_str()).collect())
}

/// Sort d'une URI d'une playlist copiée.
#[derive(Debug, PartialEq, Eq)]
enum Class {
    /// Gardée telle quelle.
    Keep,
    /// Remplacée par ce texte.
    Rewrite(String),
    /// Refusée : jamais téléchargée, remplacée par [`REFUSED_URI`].
    Refused,
}

/// Résolution locale d'une URI relative (chemin seul) depuis le dossier de la playlist rangée
/// en `stored` : segments décodés, `Err(())` si elle remonte au-dessus de la racine du serveur,
/// `Ok(None)` si elle ne se décide pas (segment illisible).
fn local_walk(stored: &[Seg], written: &str) -> Result<Option<Vec<String>>, ()> {
    let path = written.split(['?', '#']).next().unwrap_or_default();
    let mut cur: Vec<String> = stored[..stored.len() - 1]
        .iter()
        .map(|(n, _)| n.clone())
        .collect();
    for piece in path.split('/') {
        let Some(d) = percent_decode(piece) else {
            return Ok(None);
        };
        match d.as_str() {
            "." => {}
            ".." => {
                // `cur[0]` : dossier de l'hôte.
                if cur.len() <= 1 {
                    return Err(());
                }
                cur.pop();
            }
            _ => cur.push(d),
        }
    }
    Ok(Some(cur))
}

/// URI relative depuis le dossier de `stored` vers `target`.
fn relative(stored: &[Seg], target: &[Seg]) -> String {
    let from = &stored[..stored.len() - 1];
    let common = from
        .iter()
        .zip(&target[..target.len() - 1])
        .take_while(|(a, b)| a.0 == b.0)
        .count();
    let mut parts: Vec<&str> = vec![".."; from.len() - common];
    parts.extend(target[common..].iter().map(|(_, w)| w.as_str()));
    let s = parts.join("/");
    // Un 1er segment à « : » se lirait comme un schéma.
    if common == from.len() && target[common].1.contains(':') {
        format!("./{s}")
    } else {
        s
    }
}

/// Sort de l'URI `written` d'une playlist lue avec la base `base` et rangée en `stored`
/// (`remote` : URI qui reste distante), et son URL. Refus par défaut (revue S13) : une URI qui
/// ne se résout pas contre `base` (`///etc/passwd` : hôte vide en `http`, mais fichier local
/// depuis une base `file://`), ou plus longue que [`MAX_URI_BYTES`] (écrite ou résolue), est
/// refusée, jamais laissée telle quelle.
fn classify(written: &str, base: &Url, stored: &Url, remote: bool) -> (Class, Url) {
    let resolved = match base.join(written) {
        Ok(r) if written.len() <= MAX_URI_BYTES && r.as_str().len() <= MAX_URI_BYTES => r,
        _ => return (Class::Refused, refused_url(written)),
    };
    let absolute = Url::parse(written).is_ok();
    if remote {
        // Ruling 11 : seul un fichier local est refusé (`skd:`, `data:`… restent tels quels).
        let c = if resolved.scheme() == "file" {
            Class::Refused
        } else if absolute {
            Class::Keep
        } else {
            Class::Rewrite(resolved.to_string())
        };
        return (c, resolved);
    }
    if !web(&resolved) {
        return (Class::Refused, resolved);
    }
    let (Some(target), Some(from)) = (rel_segs(&resolved), rel_segs(stored)) else {
        return (Class::Refused, resolved);
    };
    let relative_path = !absolute && !written.starts_with('/');
    if relative_path {
        match local_walk(&from, written) {
            Err(()) => return (Class::Refused, resolved),
            Ok(Some(walked))
                if walked.len() == target.len()
                    && walked.iter().zip(&target).all(|(a, b)| *a == b.0) =>
            {
                return (Class::Keep, resolved);
            }
            Ok(_) => {}
        }
    }
    (Class::Rewrite(relative(&from, &target)), resolved)
}

/// Playlist réécrite : seules les URI absolues ou d'un autre hôte (ou qui ne désigneraient pas
/// la même ressource une fois copiées) deviennent relatives vers `<hôte>/…`, les URI refusées
/// (fichier local, chemin hors de la destination, URI qui ne se résout pas ou trop longue)
/// reçoivent [`REFUSED_URI`] ; même nombre de lignes. `None` : rien à réécrire (copie octet
/// pour octet).
#[must_use]
pub fn rewrite_playlist(text: &str, base: &Url) -> Option<String> {
    let mut room = u64::MAX;
    rewrite_at(
        ManifestKind::Hls,
        text,
        base,
        base,
        None,
        &mut room,
        &AtomicBool::new(false),
    )
    .ok()
    .and_then(|r| r.text)
}

/// Une URI d'un manifeste, telle que l'extracteur la voit ([`spans`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UriSpan {
    /// Octets de la valeur dans le texte (attribut, texte d'un élément, ligne).
    pub range: Range<usize>,
    /// URI laissée distante : rendue absolue, refusée si elle désigne un fichier.
    pub remote: bool,
    /// DASH : places des `BaseURL` qui la précèdent, du MPD à la Representation ; HLS : vide.
    pub base_chain: Vec<Range<usize>>,
    /// DASH : modèle à développer avant tout contrôle.
    pub template: Option<TemplateVars>,
    pub role: SpanRole,
    /// DASH : valeur d'un attribut (sinon texte d'un élément).
    pub attribute: bool,
}

/// Rôle d'une URI dans la résolution des autres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SpanRole {
    /// Désigne une ressource, ou reste distante.
    Leaf,
    /// `BaseURL` qui entre dans la chaîne de son niveau.
    Base,
    /// `BaseURL` de rechange, ou mal placée : dans aucune chaîne.
    Alternate,
}

/// Valeurs réelles des Representations qui héritent d'un modèle, de même rang dans les deux listes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct TemplateVars {
    pub rep_ids: Vec<String>,
    pub bandwidths: Vec<u64>,
    /// Une autre Representation, qu'un autre lecteur lirait, pourrait changer le chemin.
    pub doubtful: bool,
}

/// URI de `text`, dans l'ordre du texte : HLS, celles d'**une ligne** (sans sa fin ; au plus
/// [`MAX_URI_SPANS`]) ; DASH, celles du MPD entier ([`ma_dash::mpd_uris`] ; au plus
/// [`ma_dash::MAX_URIS_PER_ELEMENT`] par élément), une valeur héritée sous plusieurs chaînes de
/// `BaseURL` y revenant une fois par chaîne. `on` : URL citée par une erreur.
pub(super) fn spans(
    format: ManifestKind,
    text: &str,
    cancel: &AtomicBool,
    on: &Url,
) -> Result<Vec<UriSpan>, CopyError> {
    match format {
        ManifestKind::Hls => {
            let found = uri_spans(text);
            if found.len() > MAX_URI_SPANS {
                return Err(over(BudgetCause::UrisPerLine, false));
            }
            Ok(found
                .into_iter()
                .map(|(range, remote)| UriSpan {
                    range,
                    remote,
                    base_chain: Vec::new(),
                    template: None,
                    role: SpanRole::Leaf,
                    attribute: false,
                })
                .collect())
        }
        ManifestKind::Dash => mpd::spans(text, cancel, on),
    }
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
/// [`CANCEL_EVERY`] lignes ou URI. Un MPD passe par [`mpd::rewrite`] et [`mpd::confine`].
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
        let found = spans(ManifestKind::Hls, body, cancel, on_cancel)?;
        match hls::line(body, found.iter().map(|s| s.range.clone())) {
            hls::Line::Same => {}
            hls::Line::Blank(n) => out.replace(&(start..start + n), "")?,
            hls::Line::Refused(by) => {
                refused.push(refused_url(body.trim()));
                out.replace(&(start..start + body.len()), &by)?;
            }
        }
        for span in found {
            if ticker.tick() {
                return Err(cancelled(on_cancel));
            }
            let mut range = start + span.range.start..start + span.range.end;
            if range.start < out.at {
                continue;
            }
            let written = &body[span.range.clone()];
            let uri_line = !body.trim_start().starts_with('#');
            let bare = !uri_line && !body[..span.range.start].ends_with('"');
            let by = decide(written, span.remote, bare).or_else(|| {
                // Un blanc devant une adresse absolue en cache le schéma.
                (uri_line && span.range.start > 0 && Url::parse(written).is_ok())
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

/// URL du plan rangée sous un nom local ([`Builder::url_of`]).
type PlannedUrl<'a> = &'a dyn Fn(&Path) -> Option<&'a Url>;

/// Ressources du plan, vues par la réécriture.
#[derive(Clone, Copy)]
struct Planned<'a> {
    url_of: PlannedUrl<'a>,
    /// Leurs noms locaux (DASH : recherche de ceux qu'un modèle développe ; HLS : vide).
    names: &'a mpd::Names<'a>,
}

/// Ce qu'un manifeste copié peut désigner sur le disque.
struct Allowed<'a> {
    /// Destination (chemin absolu).
    root: &'a Path,
    /// Noms locaux des ressources du plan, sauf celles de [`Self::unusable`].
    rels: HashSet<&'a Path>,
    /// Les mêmes, pour les modèles (DASH ; HLS : vide).
    names: mpd::Names<'a>,
    /// Ressources à l'emplacement inutilisable (lien, dossier…) : jamais désignées (DASH ; HLS :
    /// vide, elles manquent à [`Self::rels`]).
    unusable: mpd::Names<'a>,
}

impl Allowed<'_> {
    fn file(&self, p: &Path) -> bool {
        p.strip_prefix(self.root)
            .is_ok_and(|r| self.rels.contains(r))
    }
}

/// Comme [`rewrite_playlist`], pour une playlist lue avec la base `base` (URL finale) et rangée
/// à l'emplacement de `stored` (URL demandée). `planned` (copie) : ressource du plan d'un nom
/// local ; une URI de ressource copiée qui n'y est pas (ou y désigne une autre URL) devient
/// absolue (distante). Sortie bornée par `room` (`ManifestBudget`), annulable. MPD :
/// [`mpd::rewrite`].
fn rewrite_at(
    format: ManifestKind,
    text: &str,
    base: &Url,
    stored: &Url,
    planned: Option<Planned<'_>>,
    room: &mut u64,
    cancel: &AtomicBool,
) -> Result<Rewritten, CopyError> {
    if format == ManifestKind::Dash {
        return mpd::rewrite(text, base, stored, planned, room, cancel);
    }
    let mut refused = Vec::new();
    let mut out = map_uris(text, room, cancel, stored, |written, remote, _| {
        let (class, resolved) = classify(written, base, stored, remote);
        let in_plan = |p: Planned<'_>| {
            safe_rel(&resolved)
                .and_then(|r| (p.url_of)(&r).cloned())
                .is_some_and(|u| same_resource(&u, &resolved))
        };
        let absolute = Url::parse(written).is_ok();
        let class = if class == Class::Refused {
            class
        } else if remote || planned.is_some_and(|p| !in_plan(p)) {
            match hls::stays_remote(written) {
                hls::Remote::Refused => Class::Refused,
                hls::Remote::Keep if absolute => Class::Keep,
                _ => Class::Rewrite(resolved.to_string()),
            }
        } else if class == Class::Keep && !hls::plain(written) {
            // Même ressource, écrite comme tout lecteur la lit.
            match (rel_segs(stored), rel_segs(&resolved)) {
                (Some(from), Some(target)) => Class::Rewrite(relative(&from, &target)),
                _ => Class::Refused,
            }
        } else {
            class
        };
        apply(class, resolved, &mut refused)
    })?;
    out.refused.append(&mut refused);
    Ok(out)
}

/// Texte qui remplace une URI de sort `class` (`None` : gardée) ; `url` notée si elle est refusée.
fn apply(class: Class, url: Url, refused: &mut Vec<Url>) -> Option<String> {
    match class {
        Class::Keep => None,
        Class::Rewrite(s) => Some(s),
        Class::Refused => {
            refused.push(url);
            Some(REFUSED_URI.to_string())
        }
    }
}

/// Contrôle final d'une playlist écrite en `local` (chemin complet) : chaque URI émise, résolue
/// depuis l'emplacement `file://` de la playlist, se résout et ne désigne un fichier local que
/// s'il est une ressource du plan sous la destination (`allowed`, chemin complet), de même pour
/// tout lecteur ([`hls::plain`], [`hls::stays_remote`], [`hls::line`]) ; toute autre
/// reçoit [`REFUSED_URI`]. Rend le texte corrigé (`None` : inchangé) et les URL refusées. MPD :
/// [`mpd::confine`] (chaîne des `BaseURL`, modèles développés).
///
/// Le texte rendu est un point fixe : un remplacement change la longueur d'une ligne, donc ce qu'en
/// lit un lecteur qui la coupe ([`hls::line`]) ; le contrôle est refait sur sa propre sortie jusqu'à
/// ce qu'il n'y change plus rien. Chaque passage est décompté de `room` ; au-delà de
/// [`MAX_CONFINE_PASSES`], `ManifestBudget`.
fn confine(
    format: ManifestKind,
    text: &str,
    local: &Path,
    allowed: &Allowed<'_>,
    room: &mut u64,
    cancel: &AtomicBool,
    origin: &Url,
) -> Result<Rewritten, CopyError> {
    let mut done = Rewritten {
        text: None,
        refused: Vec::new(),
    };
    for _ in 0..MAX_CONFINE_PASSES {
        let now = done.text.as_deref().unwrap_or(text);
        let mut pass = confine_once(format, now, local, allowed, room, cancel, origin)?;
        done.refused.append(&mut pass.refused);
        if pass.text.is_none() {
            return Ok(done);
        }
        done.text = pass.text;
    }
    Err(over(BudgetCause::Rewrite, false))
}

/// Un passage de [`confine`].
fn confine_once(
    format: ManifestKind,
    text: &str,
    local: &Path,
    allowed: &Allowed<'_>,
    room: &mut u64,
    cancel: &AtomicBool,
    origin: &Url,
) -> Result<Rewritten, CopyError> {
    let base = Url::from_file_path(local).map_err(|()| {
        CopyError::Io(std::io::Error::other(format!(
            "emplacement local sans URL : {}",
            local.display()
        )))
    })?;
    if format == ManifestKind::Dash {
        return mpd::confine(text, &base, allowed, room, cancel, origin);
    }
    let mut refused = Vec::new();
    let mut out = map_uris(text, room, cancel, origin, |written, _, _| {
        let Ok(r) = base.join(written) else {
            return apply(Class::Refused, refused_url(written), &mut refused);
        };
        let ok = written == REFUSED_URI
            || if r.scheme() == "file" {
                hls::plain(written) && r.to_file_path().is_ok_and(|p| allowed.file(&p))
            } else {
                hls::stays_remote(written) == hls::Remote::Keep
            };
        let class = if ok { Class::Keep } else { Class::Refused };
        apply(class, r, &mut refused)
    })?;
    out.refused.append(&mut refused);
    Ok(out)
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

/// Playlist lue, à réécrire une fois le plan connu (rangée sous l'URL de son `item`).
struct Pending {
    item: usize,
    base: Url,
    text: String,
}

/// Plan en construction.
pub(super) struct Builder {
    /// Format des manifestes lus (HLS à la création).
    pub(super) format: ManifestKind,
    limits: PlanLimits,
    pub(super) items: Vec<CopyItem>,
    /// Index des noms locaux : empreinte (clé aléatoire, non forgeable) du nom ⇒ rang dans
    /// `items` ; le nom lui-même n'est gardé qu'une fois, dans `items` (revue finale I-2).
    index: HashMap<u64, usize>,
    /// Rangs dont l'empreinte du nom était déjà prise par un autre nom (comparés un à un).
    index_more: Vec<usize>,
    hasher: RandomState,
    /// Empreintes des dossiers du plan (revue finale I-1).
    dirs: HashSet<u64>,
    /// Taille du plan : URL et nom local de chaque ressource (revue finale I-2).
    plan_bytes: u64,
    pending: Vec<Pending>,
    missing: MissingList,
    pub(super) live: bool,
    segments: u64,
    /// Le manifeste lu est un maître.
    master: bool,
    /// [`CopyPlan::raw`].
    pub(super) raw: HashMap<PathBuf, Vec<u8>>,
}

impl Builder {
    pub(super) fn new(limits: PlanLimits) -> Builder {
        Builder {
            format: ManifestKind::Hls,
            limits,
            items: Vec::new(),
            index: HashMap::new(),
            index_more: Vec::new(),
            hasher: RandomState::new(),
            dirs: HashSet::new(),
            plan_bytes: 0,
            pending: Vec::new(),
            missing: MissingList::default(),
            live: false,
            segments: 0,
            master: false,
            raw: HashMap::new(),
        }
    }

    pub(super) fn missing(&mut self, url: Url, reason: MissingReason) {
        self.missing.push(url, reason);
    }

    /// Rang de la ressource de nom local `rel`.
    fn find(&self, rel: &Path) -> Option<usize> {
        let at = |i: &usize| self.items[*i].rel == rel;
        match self.index.get(&self.hasher.hash_one(rel)) {
            Some(i) if at(i) => Some(*i),
            Some(_) => self.index_more.iter().copied().find(|i| at(i)),
            None => None,
        }
    }

    /// URL de la ressource de nom local `rel` (réécriture contre le plan).
    pub(super) fn url_of(&self, rel: &Path) -> Option<&Url> {
        self.find(rel).map(|i| &self.items[i].url)
    }

    /// Ajoute `item` au plan : taille du plan et dossiers comptés (`ManifestBudget` au-delà).
    pub(super) fn push(&mut self, item: CopyItem) -> Result<usize, CopyError> {
        let size = (item.url.as_str().len() + item.rel.as_os_str().len()) as u64;
        self.plan_bytes = self.plan_bytes.saturating_add(size);
        if self.plan_bytes > self.limits.plan_bytes {
            return Err(over(BudgetCause::Plan, self.master));
        }
        // Dossiers : chaque préfixe du nom (au plus `MAX_REL_DEPTH` + 1), par empreinte.
        let parts: Vec<_> = item.rel.components().collect();
        let mut h = self.hasher.build_hasher();
        for c in &parts[..parts.len().saturating_sub(1)] {
            c.as_os_str().hash(&mut h);
            self.dirs.insert(h.finish());
        }
        if self.dirs.len() as u64 > self.limits.dirs {
            return Err(over(BudgetCause::Dirs, self.master));
        }
        let i = self.items.len();
        let key = self.hasher.hash_one(&item.rel);
        match self.index.entry(key) {
            std::collections::hash_map::Entry::Occupied(_) => self.index_more.push(i),
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(i);
            }
        }
        self.items.push(item);
        Ok(i)
    }

    /// Vrai si le nom `rel` est déjà pris : par la même URL (déjà au plan), ou par une autre
    /// (`url` absente, `NameCollision`).
    pub(super) fn taken(&mut self, url: &Url, rel: &Path, ranged: bool) -> bool {
        let Some(i) = self.find(rel) else {
            return false;
        };
        if same_resource(&self.items[i].url, url) {
            self.items[i].ranged |= ranged;
        } else {
            self.missing(url.clone(), MissingReason::NameCollision);
        }
        true
    }

    /// Ressource `uri` (segment, init) d'une playlist rangée en `stored`.
    fn resource(
        &mut self,
        uri: &Uri,
        stored: &Url,
        kind: CopyKind,
        ranged: bool,
    ) -> Result<(), CopyError> {
        let (class, url) = classify(uri.as_written(), uri.base(), stored, false);
        let rel = match (class, safe_rel(&url)) {
            (Class::Refused, _) | (_, None) => {
                self.missing(url, MissingReason::Refused);
                return Ok(());
            }
            (_, Some(rel)) => rel,
        };
        if self.taken(&url, &rel, ranged) {
            return Ok(());
        }
        self.push(CopyItem {
            url,
            rel,
            expected_len: None,
            kind,
            ranged,
        })?;
        Ok(())
    }

    /// Playlist lue (`stored` : URL demandée, `base` : URL finale) ; `false` si elle est déjà
    /// au plan, si son nom est pris, ou si son emplacement n'est pas sûr.
    pub(super) fn playlist(
        &mut self,
        stored: &Url,
        base: &Url,
        (text, raw): PageText,
    ) -> Result<bool, CopyError> {
        let Some(rel) = safe_rel(stored) else {
            self.missing(stored.clone(), MissingReason::Refused);
            return Ok(false);
        };
        if self.taken(stored, &rel, false) {
            return Ok(false);
        }
        if let Some(raw) = raw {
            self.raw.insert(rel.clone(), raw);
        }
        let item = self.push(CopyItem {
            url: stored.clone(),
            rel,
            expected_len: None,
            kind: CopyKind::Manifest,
            ranged: false,
        })?;
        self.pending.push(Pending {
            item,
            base: base.clone(),
            text,
        });
        Ok(true)
    }

    /// Playlist média, ses inits et ses segments ; `ManifestBudget` au-delà de
    /// `limits.segments` segments en tout.
    fn media(
        &mut self,
        stored: &Url,
        base: &Url,
        text: PageText,
        media: &MediaPlaylist,
        cancel: &AtomicBool,
    ) -> Result<(), CopyError> {
        if !self.playlist(stored, base, text)? {
            return Ok(());
        }
        self.segments = self.segments.saturating_add(media.segments.len() as u64);
        if self.segments > self.limits.segments {
            return Err(over(BudgetCause::Segments, self.master));
        }
        self.live |= media.is_live();
        let mut ticker = Ticker { n: 0, cancel };
        for seg in &media.segments {
            if ticker.tick() {
                return Err(cancelled(stored));
            }
            if seg.gap {
                // Déclaré absent (`EXT-X-GAP`) : rien à copier.
                continue;
            }
            if let Some(map) = &seg.map {
                self.resource(&map.uri, stored, CopyKind::Init, map.byterange.is_some())?;
            }
            self.resource(&seg.uri, stored, CopyKind::Segment, seg.byterange.is_some())?;
        }
        Ok(())
    }

    /// Playlists réécrites contre le plan complet : (rel, texte à écrire, texte d'origine) ;
    /// les URI refusées sont comptées absentes. `ManifestBudget` au-delà de
    /// `limits.rewrite_bytes` octets réécrits en tout. Aucune copie du plan : les noms sont
    /// cherchés dans l'index (revue finale I-2) ; annulable.
    pub(super) fn finish(
        &mut self,
        cancel: &AtomicBool,
    ) -> Result<Vec<(PathBuf, String, String)>, CopyError> {
        let mut room = self.limits.rewrite_bytes;
        let mut out = Vec::with_capacity(self.pending.len());
        for p in std::mem::take(&mut self.pending) {
            let stored = self.items[p.item].url.clone();
            let r = {
                let me = &*self;
                let lookup = |r: &Path| me.url_of(r);
                // Un MPD par plan : ses noms sont triés une fois.
                let names = match me.format {
                    ManifestKind::Hls => mpd::Names::default(),
                    ManifestKind::Dash => {
                        mpd::Names::new(me.items.iter().map(|i| i.rel.as_path()), cancel, &stored)?
                    }
                };
                let planned = Planned {
                    url_of: &lookup,
                    names: &names,
                };
                rewrite_at(
                    me.format,
                    &p.text,
                    &p.base,
                    &stored,
                    Some(planned),
                    &mut room,
                    cancel,
                )?
            };
            for u in r.refused {
                self.missing(u, MissingReason::Refused);
            }
            let text = r.text.unwrap_or_else(|| p.text.clone());
            let item = &mut self.items[p.item];
            item.expected_len = Some(text.len() as u64);
            out.push((item.rel.clone(), text, p.text));
        }
        Ok(out)
    }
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
/// ressource une fois (EXT-X-BYTERANGE : la ressource entière, playlist inchangée), URI de clé
/// jamais incluses. Les playlists des variantes non choisies sont lues ensuite, dans le reste du
/// budget, pour leur durée seule.
///
/// # Errors
/// `Net` : lecture de `master` (`Cancelled` si `cancel` est levé), `Refused` si `master` n'est
/// pas une URL `http(s)` sûre, `Protocol` si ce n'est pas une playlist HLS ;
/// `ManifestBudget` : playlists choisies au-delà du budget de lecture du manifeste ; `Location`,
/// avant la requête concernée, si `master` ou une playlist choisie est dans un dossier que des
/// lecteurs liraient autrement.
pub fn plan_hls(
    client: &HttpClient,
    master: &Url,
    choice: &CopyChoice,
    cancel: &AtomicBool,
) -> Result<CopyPlan, CopyError> {
    plan_hls_with(client, master, choice, cancel, &PlanLimits::default())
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
    cancel: &AtomicBool,
    limits: &PlanLimits,
) -> Result<CopyPlan, CopyError> {
    let Some(manifest) = safe_rel(master) else {
        return Err(net_error(NetErrorKind::Refused, master, "URL hors http(s)").into());
    };
    // Dossiers venus de l'adresse seule ; avec la destination : [`run_copy`].
    place::check(ManifestKind::Hls, &manifest, None, master)?;
    let (base, text) = fetch_text(client, master, cancel)?;
    let used = AtomicU64::new(text.0.len() as u64);
    let (pl, _) = ma_hls::parse(&text.0, &base)
        .map_err(|_| net_error(NetErrorKind::Protocol, master, "pas une playlist HLS"))?;
    let mut b = Builder::new(*limits);
    let mut variants = Vec::new();
    let mut estimate_bytes = 0u64;
    match pl {
        Playlist::Media(m) => {
            variants.push(CopyVariant {
                rank: 0,
                bandwidth: 0,
                resolution: None,
                duration_s: duration(&m),
            });
            b.media(master, &base, text, &m, cancel)?;
        }
        Playlist::Master(mp) => {
            b.master = true;
            b.playlist(master, &base, text)?;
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
            // Playlists choisies (une lecture par URL), puis les autres variantes (durées).
            // Index par URL (temps constant, revue S16) ; borne des playlists choisies tenue dès
            // qu'elle est franchie ; variantes non choisies : au plus autant (lues ensuite dans
            // ce qui reste de la borne).
            let mut wanted: Vec<(Url, Vec<Purpose>)> = Vec::new();
            let mut wanted_at: HashMap<Url, usize> = HashMap::new();
            let mut others: Vec<(Url, Vec<usize>)> = Vec::new();
            let mut others_at: HashMap<Url, usize> = HashMap::new();
            let mut ticker = Ticker { n: 0, cancel };
            let mut add = |b: &mut Builder,
                           uri: &Uri,
                           purpose: Purpose,
                           want: bool|
             -> Result<(), CopyError> {
                if ticker.tick() {
                    return Err(cancelled(master));
                }
                match classify(uri.as_written(), uri.base(), master, false) {
                    (Class::Refused, u) if want => b.missing(u, MissingReason::Refused),
                    (Class::Refused, _) => {}
                    (_, u) if want => {
                        if let Some(rel) = safe_rel(&u) {
                            place::check(ManifestKind::Hls, &rel, None, &u)?;
                        }
                        if let Some(&k) = wanted_at.get(&u) {
                            wanted[k].1.push(purpose);
                        } else {
                            if wanted.len() >= limits.media_playlists {
                                return Err(over(BudgetCause::Playlists, true));
                            }
                            wanted_at.insert(u.clone(), wanted.len());
                            wanted.push((u, vec![purpose]));
                        }
                    }
                    (_, u) => {
                        if let Purpose::Variant(i) = purpose {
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
                }
                Ok(())
            };
            for (i, v) in mp.variants.iter().enumerate() {
                add(&mut b, &v.uri, Purpose::Variant(i), chosen(i))?;
            }
            if choice.audio {
                let groups: HashSet<&str> = mp
                    .variants
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| chosen(*i))
                    .filter_map(|(_, v)| v.audio.as_deref())
                    .collect();
                for r in &mp.renditions {
                    if r.kind == RenditionKind::Audio
                        && groups.contains(r.group_id.as_str())
                        && let Some(u) = &r.uri
                    {
                        add(&mut b, u, Purpose::Audio, true)?;
                    }
                }
            }
            if choice.iframe {
                for (i, v) in mp.iframe_variants.iter().enumerate() {
                    add(&mut b, &v.uri, Purpose::IFrame(i), true)?;
                }
            }
            let urls: Vec<Url> = wanted.iter().map(|(u, _)| u.clone()).collect();
            let fetched = if urls.is_empty() {
                Vec::new()
            } else {
                fetch_all(client, &urls, &used, limits.text_bytes, cancel)?
            };
            let mut read: HashMap<Url, f64> = HashMap::new();
            for ((url, purposes), got) in wanted.into_iter().zip(fetched) {
                if matches!(got, Got::OverBudget) {
                    return Err(over(BudgetCause::Text, true));
                }
                match parsed(got) {
                    Ok((final_url, body, media)) => {
                        let d = duration(&media);
                        read.insert(url.clone(), d);
                        for p in &purposes {
                            match *p {
                                Purpose::Variant(i) => {
                                    variants[i].duration_s = d;
                                    estimate_bytes = estimate_bytes
                                        .saturating_add(estimate(variants[i].bandwidth, d));
                                }
                                Purpose::IFrame(i) => {
                                    let bw = mp.iframe_variants[i].bandwidth.unwrap_or(0);
                                    estimate_bytes = estimate_bytes.saturating_add(estimate(bw, d));
                                }
                                Purpose::Audio => {}
                            }
                        }
                        b.media(&url, &final_url, body, &media, cancel)?;
                    }
                    Err(reason) => b.missing(url, reason),
                }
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
    let rewrites = b.finish(cancel)?;
    Ok(CopyPlan {
        format: b.format,
        items: b.items,
        rewrites,
        estimate_bytes,
        live: b.live,
        manifest,
        origin: master.clone(),
        missing: b.missing.list,
        missing_more: b.missing.more,
        variants,
        reps: Vec::new(),
        online: 0,
        xlinks: 0,
        raw: b.raw,
        at: None,
        replace: false,
    })
}

/// `path` suivi de `suffix`.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Vrai si `path` est un fichier ordinaire de contenu `bytes`.
fn holds(path: &Path, bytes: &[u8]) -> bool {
    is_regular(path) == Some(bytes.len() as u64) && std::fs::read(path).is_ok_and(|b| b == bytes)
}

/// Garde ce qui se trouve à `path`, s'il y a quelque chose d'autre que `bytes`, sous un nom libre
/// (`<nom>.old-1`, `.old-2`…), jamais par-dessus un fichier existant : ce peut être à l'utilisateur.
/// Jamais un dossier ([`not_a_folder`], à appeler avant).
fn set_aside(path: &Path, bytes: &[u8]) -> Result<(), CopyError> {
    if std::fs::symlink_metadata(path).is_err() || holds(path, bytes) {
        return Ok(());
    }
    for n in 1..=MAX_ASIDE {
        let kept = with_suffix(path, &format!(".old-{n}"));
        if matches!(link_new(path, &kept).map_err(CopyError::Io)?, Linked::Done) {
            return Ok(());
        }
    }
    Err(CopyError::Occupied {
        path: path.to_owned(),
        folder: false,
    })
}

/// Refuse un dossier à la place d'un fichier (un lien n'en est pas un) : il peut contenir les segments
/// de la copie, et n'est jamais déplacé.
fn not_a_folder(path: &Path) -> Result<(), CopyError> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return Err(CopyError::Occupied {
            path: path.to_owned(),
            folder: true,
        });
    }
    Ok(())
}

/// Écrit `bytes` dans `path` (remplacé s'il existe) par un fichier `.part` renommé ; `budget` :
/// celui qui a compté ces octets, prévenu du fichier.
fn write_replace(
    path: &Path,
    bytes: &[u8],
    budget: Option<&dyn CopyBudget>,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Nom propre à l'application : le `<nom>.part` d'un autre programme n'est pas touché.
    let (part, mut file) = create_part(path.parent().unwrap_or(Path::new(".")))?;
    if let Some(b) = budget {
        b.opened(&part, &file);
    }
    let r = file
        .write_all(bytes)
        .and_then(|()| std::fs::rename(&part, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    if let Some(b) = budget {
        if r.is_ok() {
            b.kept(&part);
        } else {
            b.removed(&part);
        }
    }
    r
}

/// Fichier ordinaire (jamais un lien, un dossier…).
fn is_regular(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
}

/// Donne à `part` son nom `path` sans jamais remplacer un fichier
/// ([`ma_net::download::link_new`], comme le téléchargement d'une ressource) ; un fichier
/// ordinaire apparu entre-temps est gardé (copie déjà complète, `Ok(true)`), tout autre chose à
/// sa place rend `Ok(false)` (emplacement inutilisable). `part` n'existe plus au retour.
fn commit(part: &Path, path: &Path) -> std::io::Result<bool> {
    match link_new(part, path) {
        Ok(Linked::Done) => Ok(true),
        Ok(Linked::Taken) => {
            std::fs::remove_file(part)?;
            Ok(is_regular(path).is_some())
        }
        Err(e) => {
            let _ = std::fs::remove_file(part);
            Err(e)
        }
    }
}

/// Donne à `part` le nom `path` d'un fichier ordinaire périmé, remplacé d'un coup ; `Ok(false)` si
/// autre chose a pris sa place (`rename` remplacerait un lien, sans jamais le suivre). `part`
/// n'existe plus au retour.
fn commit_over(part: &Path, path: &Path) -> std::io::Result<bool> {
    let done = match std::fs::symlink_metadata(path) {
        Ok(md) if !md.is_file() => Ok(false),
        _ => std::fs::rename(part, path).map(|()| true),
    };
    if !matches!(done, Ok(true)) {
        let _ = std::fs::remove_file(part);
    }
    done
}

fn disk_full(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    )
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

/// Pourquoi le corps reçu dans `file` n'est pas gardé : un manifeste à la place d'un segment ou
/// d'un init, ou un corps illisible, donc impossible à juger ; `None` : gardé.
fn refused_body(kind: CopyKind, file: &File) -> Option<MissingReason> {
    if !matches!(kind, CopyKind::Segment | CopyKind::Init) {
        return None;
    }
    match head_of(file) {
        Ok(head) => is_manifest(&head).then_some(MissingReason::NotMedia),
        Err(_) => Some(MissingReason::Unwritable),
    }
}

/// Issue d'un fichier.
enum Fetch {
    Done,
    Missing(MissingReason),
    /// Copie arrêtée : annulation, budget dépassé, ou erreur fatale (posée dans `fatal`).
    Stop,
}

/// Budget d'octets d'une copie ([`run_copy`]) : place que la copie peut occuper, comptée par
/// blocs du disque ([`DISK_BLOCK`]). Un nombre est un budget fixe.
pub trait CopyBudget: Sync {
    /// Octets que la copie peut avoir occupés en tout, `written` l'étant déjà et `want` de plus
    /// étant demandés ; appelé au début, puis chaque fois que l'occupation approche de la
    /// permission précédente (moins de 1 Mio d'écart). Peut grandir (réservation prise sous un
    /// verrou partagé avec d'autres téléchargements) ou non ; au-delà, la copie s'arrête
    /// ([`CopyError::NoSpace`]).
    fn allow(&self, written: u64, want: u64) -> u64;

    /// Plus haut que [`Self::allow`] puisse jamais rendre : plafond d'une lecture dont la
    /// longueur annoncée le dépasse (refusée dès ses en-têtes).
    fn ceiling(&self) -> u64;

    /// Fichier `file` créé par la copie à `part`, encore vide : appelé avant toute écriture.
    /// Toute place mesurée sur le disque peut ainsi écarter les fichiers de la copie, déjà
    /// comptés par elle.
    fn opened(&self, part: &Path, file: &File) {
        let _ = (part, file);
    }

    /// Le fichier créé à `part` a reçu son nom final : il est gardé.
    fn kept(&self, part: &Path) {
        let _ = part;
    }

    /// Le fichier créé à `part` a été supprimé.
    fn removed(&self, part: &Path) {
        let _ = part;
    }
}

impl CopyBudget for u64 {
    fn allow(&self, _: u64, _: u64) -> u64 {
        *self
    }

    fn ceiling(&self) -> u64 {
        *self
    }
}

/// Place comptée pour un fichier de `len` octets : son corps et un bloc du disque (fin de bloc,
/// inœud), comme pour chaque fichier copié.
fn on_disk(len: u64) -> u64 {
    len.saturating_add(DISK_BLOCK)
}

/// État partagé d'une copie.
struct Shared<'a> {
    plan: &'a CopyPlan,
    done: AtomicU32,
    total: u32,
    /// Octets des fichiers faits ou en cours (progression ; fichiers sautés compris).
    bytes: AtomicU64,
    /// Place occupée par cette copie (budget) : corps reçus, un bloc par fichier en cours ou
    /// fait, un bloc par dossier créé.
    written: AtomicU64,
    budget: &'a dyn CopyBudget,
    /// Dernière permission du budget ([`CopyBudget::allow`]).
    allowed: AtomicU64,
    /// Tenu pendant une demande de permission (une à la fois).
    grow: Mutex<()>,
    /// Tenu pendant la création des dossiers d'un fichier et sa validation, ou le retrait de
    /// ses dossiers (revue N3) : un dossier n'est jamais retiré entre le moment où un autre fil
    /// le voit présent et celui où il y valide son fichier.
    dirs: Mutex<()>,
    /// Jeton des lectures : levé par l'annulation, un dépassement du budget ou une erreur fatale.
    halt: AtomicBool,
    over: AtomicBool,
    fatal: Mutex<Option<CopyError>>,
    /// [`CopyOutcome::replaced`] et [`CopyOutcome::unverified`].
    replaced: AtomicU32,
    unverified: AtomicU32,
    /// `HEAD` en échec d'affilée, par serveur ([`MAX_HEAD_FAILURES`]).
    head_failures: Mutex<HashMap<url::Origin, u32>>,
    progress: &'a (dyn Fn(CopyProgress) + Sync),
}

/// Raison de ne rien écrire, remplacer ni supprimer à `path` : un dossier entre la destination
/// `dest` et lui est un lien symbolique, qui mènerait ailleurs ; `None` s'il n'y en a pas. Jugé juste
/// avant chaque usage : un lien posé entre ce contrôle et l'usage n'est pas vu (docs/05, M8g).
fn refusal(dest: &Path, path: &Path) -> Option<MissingReason> {
    let dirs = path.parent()?.strip_prefix(dest).ok()?;
    let mut cur = dest.to_owned();
    dirs.components().find_map(|name| {
        cur.push(name);
        is_link(&cur).then(|| link(dest, cur.clone()))
    })
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}

/// Raison d'un lien `path` sous `dest`. Un lien sans cible lisible n'est pas dit « hors ».
fn link(dest: &Path, path: PathBuf) -> MissingReason {
    let outside = match (std::fs::canonicalize(&path), std::fs::canonicalize(dest)) {
        (Ok(target), Ok(root)) => !target.starts_with(root),
        _ => false,
    };
    MissingReason::Link { path, outside }
}

/// Raison d'un emplacement `path` déjà pris : lien, ou autre chose.
fn occupied(dest: &Path, path: &Path) -> MissingReason {
    if is_link(path) {
        link(dest, path.to_owned())
    } else {
        MissingReason::Occupied {
            path: path.to_owned(),
        }
    }
}

/// [`refusal`] d'un manifeste : la copie échoue.
fn allowed_page(dest: &Path, path: &Path) -> Result<(), CopyError> {
    match refusal(dest, path) {
        Some(MissingReason::Link { path, outside }) => Err(CopyError::Link { path, outside }),
        _ => Ok(()),
    }
}

/// Playlists et `.orig` déjà là, dans un dossier sans copie finie : refusés s'ils ne sont pas
/// exactement ceux de ce plan (copie interrompue pendant leur écriture). Ailleurs, ils sont gardés à
/// l'écriture ([`set_aside`]).
fn foreign_pages(
    plan: &CopyPlan,
    dest: &Path,
    linked: &HashMap<&Path, MissingReason>,
) -> Result<(), CopyError> {
    for (rel, text, orig) in &plan.rewrites {
        if linked.contains_key(rel.as_path()) {
            continue;
        }
        let path = dest.join(rel);
        let received = plan.raw.get(rel).map_or(orig.as_bytes(), Vec::as_slice);
        for (path, bytes) in [
            (with_suffix(&path, ORIG_SUFFIX), received),
            (path, text.as_bytes()),
        ] {
            not_a_folder(&path)?;
            let there = std::fs::symlink_metadata(&path).is_ok();
            if there && !holds(&path, bytes) && !in_copied_folder(dest, &path) {
                return Err(CopyError::Occupied {
                    path,
                    folder: false,
                });
            }
        }
    }
    Ok(())
}

/// Une copie s'est terminée dans le dossier de `path` ou plus haut, sous `dest` (celle d'un maître
/// range ses playlists sous le sien).
fn in_copied_folder(dest: &Path, path: &Path) -> bool {
    let dirs = path.ancestors().skip(1);
    dirs.take_while(|d| *d != dest && d.starts_with(dest))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .any(|d| {
            d.flatten()
                .any(|e| e.file_name().as_bytes().ends_with(ORIGIN_SUFFIX.as_bytes()))
        })
}

/// Sort d'un fichier déjà présent ([`Shared::present`]).
enum Present {
    /// Gardé : même taille, ou taille que le serveur ne donne pas.
    Keep,
    /// Taille différente : à reprendre.
    Stale,
    Stop,
}

impl Shared<'_> {
    fn report(&self) {
        (self.progress)(CopyProgress {
            files_done: self.done.load(Ordering::SeqCst),
            files_total: self.total,
            bytes: self.bytes.load(Ordering::SeqCst),
            bytes_estimate: self.plan.estimate_bytes,
            occupied: self.written.load(Ordering::SeqCst),
        });
    }

    fn fatal(&self, e: CopyError) -> Fetch {
        self.halt.store(true, Ordering::SeqCst);
        self.fatal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(e);
        Fetch::Stop
    }

    fn no_space(&self) -> CopyError {
        CopyError::NoSpace {
            written: self.written.load(Ordering::SeqCst),
            limit: self.allowed.load(Ordering::SeqCst),
        }
    }

    /// Juge le fichier de `len` octets déjà présent pour `item` : taille attendue du plan, sinon
    /// celle qu'annonce le serveur (`HEAD`). Une taille que le serveur ne donne pas fait garder le
    /// fichier, compté non vérifié. Un serveur dont [`MAX_HEAD_FAILURES`] `HEAD` d'affilée échouent
    /// n'est plus interrogé : muet, il coûterait un délai par fichier.
    fn present(&self, client: &HttpClient, item: &CopyItem, len: u64) -> Present {
        let same = |n: u64| {
            if n == len {
                Present::Keep
            } else {
                Present::Stale
            }
        };
        if let Some(n) = item.expected_len {
            return same(n);
        }
        let failures = || {
            self.head_failures
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let origin = item.url.origin();
        let silent = failures().get(&origin).copied().unwrap_or(0) >= MAX_HEAD_FAILURES;
        if !silent {
            match client.head(&item.url, &self.halt) {
                Ok(m) => {
                    failures().remove(&origin);
                    if let Some(n) = m.len {
                        return same(n);
                    }
                }
                Err(e) if e.kind == NetErrorKind::Cancelled => return Present::Stop,
                // Réponse du serveur sur cette ressource : il répond aux `HEAD`.
                Err(e) if matches!(e.kind, NetErrorKind::Status(404 | 410)) => {
                    failures().remove(&origin);
                }
                Err(_) => *failures().entry(origin).or_default() += 1,
            }
        }
        self.unverified.fetch_add(1, Ordering::SeqCst);
        Present::Keep
    }

    /// `n` octets reçus en plus (ou en moins, reprise depuis le début) pour le fichier en
    /// cours.
    fn add(&self, delta: i128) {
        let d = u64::try_from(delta.unsigned_abs()).unwrap_or(u64::MAX);
        if delta >= 0 {
            self.bytes.fetch_add(d, Ordering::SeqCst);
            self.charge(d);
        } else {
            self.bytes.fetch_sub(d, Ordering::SeqCst);
            self.refund(d);
        }
    }

    /// `n` octets de place occupée en plus ; au-delà de la permission (après une demande de
    /// plus), la copie s'arrête.
    fn charge(&self, n: u64) -> bool {
        let w = self
            .written
            .fetch_add(n, Ordering::SeqCst)
            .saturating_add(n);
        let mut allowed = self.allowed.load(Ordering::SeqCst);
        if w.saturating_add(GRANT_SLACK) > allowed {
            let _g = self.grow.lock().unwrap_or_else(PoisonError::into_inner);
            allowed = self.allowed.load(Ordering::SeqCst);
            if w.saturating_add(GRANT_SLACK) > allowed {
                allowed = self.budget.allow(w, GRANT_SLACK);
                self.allowed.store(allowed, Ordering::SeqCst);
            }
        }
        if w > allowed {
            self.over.store(true, Ordering::SeqCst);
            self.halt.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }

    /// `n` octets de place rendus (fichier ou dossier retirés).
    fn refund(&self, n: u64) {
        self.written.fetch_sub(n, Ordering::SeqCst);
    }
}

/// Dossiers manquants entre `dest` (exclu) et `dir` (compris), du plus haut au plus profond.
fn missing_dirs(dest: &Path, dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut cur = dir;
    while cur != dest && cur.starts_with(dest) && std::fs::symlink_metadata(cur).is_err() {
        out.push(cur.to_path_buf());
        match cur.parent() {
            Some(p) => cur = p,
            None => break,
        }
    }
    out.reverse();
    out
}

/// Retire les dossiers `dirs` créés pour un fichier qui n'a pas abouti (du plus profond au plus
/// haut ; un dossier qu'un autre fichier occupe entre-temps reste) ; rend la place de ceux
/// retirés. Appelé sous le verrou des dossiers ([`place`]).
fn remove_dirs(dirs: &[PathBuf], sh: &Shared<'_>) {
    for d in dirs.iter().rev() {
        if std::fs::remove_dir(d).is_ok() {
            sh.refund(DISK_BLOCK);
        }
    }
}

/// Issue de [`place`].
enum Placed {
    Done,
    /// Budget franchi par un dossier à créer.
    NoSpace,
    /// Emplacement inutilisable, et pourquoi.
    Unusable(MissingReason),
    Io(std::io::Error),
}

/// Crée les dossiers manquants de `path` (comptés avant d'être créés) et y valide `part`
/// (`replace` : à la place du fichier périmé d'une copie précédente) ; un
/// échec retire les dossiers créés ici (vides seulement). Le tout sous le verrou des dossiers
/// (revue N3) : ni le transfert ni l'écriture du corps n'y sont.
fn place(dest: &Path, path: &Path, part: &Path, replace: bool, sh: &Shared<'_>) -> Placed {
    let _dirs = sh.dirs.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(reason) = refusal(dest, path) {
        return Placed::Unusable(reason);
    }
    let dirs = path
        .parent()
        .map(|p| missing_dirs(dest, p))
        .unwrap_or_default();
    let mut made: Vec<PathBuf> = Vec::new();
    for d in &dirs {
        if !sh.charge(DISK_BLOCK) {
            sh.refund(DISK_BLOCK);
            remove_dirs(&made, sh);
            return Placed::NoSpace;
        }
        match std::fs::create_dir(d) {
            Ok(()) => made.push(d.clone()),
            // Créé entre-temps par un autre fil : sa place est comptée par lui.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                sh.refund(DISK_BLOCK);
            }
            Err(e) => {
                sh.refund(DISK_BLOCK);
                remove_dirs(&made, sh);
                return Placed::Io(e);
            }
        }
    }
    let placed = if replace {
        commit_over(part, path)
    } else {
        commit(part, path)
    };
    match placed {
        Ok(true) => Placed::Done,
        Ok(false) => {
            remove_dirs(&made, sh);
            Placed::Unusable(occupied(dest, path))
        }
        Err(e) => {
            remove_dirs(&made, sh);
            Placed::Io(e)
        }
    }
}

/// Copie d'un fichier du plan ; celui d'une copie précédente est jugé d'abord ([`Shared::present`]).
/// Périmé, il est remplacé (si [`CopyPlan::replace`] ; sinon il est
/// laissé et la ressource absente) une fois le nouveau corps reçu et reconnu ; une copie arrêtée le garde. Si
/// la ressource est finalement absente, il est retiré : la copie ne montre jamais un ancien
/// contenu pour une ressource qu'elle dit absente.
fn fetch_item(
    client: &HttpClient,
    item: &CopyItem,
    dest: &Path,
    cancel: &AtomicBool,
    sh: &Shared<'_>,
) -> Fetch {
    let path = dest.join(&item.rel);
    if let Some(reason) = refusal(dest, &path) {
        return Fetch::Missing(reason);
    }
    let old = match std::fs::symlink_metadata(&path) {
        Err(_) => return fetch_body(client, item, dest, false, cancel, sh),
        // Dossier, lien, autre chose : jamais suivi ni remplacé.
        Ok(md) if !md.is_file() => return Fetch::Missing(occupied(dest, &path)),
        Ok(md) => md.len(),
    };
    match sh.present(client, item, old) {
        Present::Keep => {
            sh.bytes.fetch_add(old, Ordering::SeqCst);
            return Fetch::Done;
        }
        Present::Stop => return Fetch::Stop,
        Present::Stale if !sh.plan.replace => return Fetch::Missing(occupied(dest, &path)),
        Present::Stale => {}
    }
    let got = fetch_body(client, item, dest, true, cancel, sh);
    match &got {
        // Même taille qu'avant : la taille annoncée était fausse, elle ne prouvait rien.
        Fetch::Done if is_regular(&path) == Some(old) => {
            sh.unverified.fetch_add(1, Ordering::SeqCst);
        }
        Fetch::Done => {
            sh.replaced.fetch_add(1, Ordering::SeqCst);
        }
        // Emplacement inutilisable : le manifeste ne le désigne pas (contrôle final).
        Fetch::Stop => {}
        Fetch::Missing(reason) if reason.bars_place() => {}
        Fetch::Missing(_) => {
            if is_regular(&path).is_some() && refusal(dest, &path).is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    got
}

/// Transfert d'un fichier du plan (`replace` : à la place d'un fichier périmé). Le corps est écrit dans un fichier partiel à la racine de la
/// destination ([`create_part`]) ; les dossiers du fichier ne sont créés qu'une fois le corps reçu et
/// reconnu (revue finale I-1 : une ressource absente ne crée aucun dossier), puis le fichier est
/// validé ; tout ce qui a été créé pour un fichier qui n'aboutit pas est retiré.
#[allow(clippy::too_many_lines)] // un cas par issue d'un fichier
fn fetch_body(
    client: &HttpClient,
    item: &CopyItem,
    dest: &Path,
    replace: bool,
    cancel: &AtomicBool,
    sh: &Shared<'_>,
) -> Fetch {
    let path = dest.join(&item.rel);
    let local = |e: std::io::Error| {
        if disk_full(&e) {
            sh.fatal(sh.no_space())
        } else {
            // Emplacement inutilisable (un fichier tient lieu de dossier…) : ressource absente.
            Fetch::Missing(MissingReason::Unwritable)
        }
    };
    let (part, mut file) = match create_part(dest) {
        Ok(x) => x,
        Err(e) => return local(e),
    };
    let part = part.as_path();
    sh.budget.opened(part, &file);
    // Un bloc pour le fichier (sa fin de bloc, son inœud), rendu s'il n'aboutit pas.
    if !sh.charge(DISK_BLOCK) {
        drop(file);
        let _ = std::fs::remove_file(part);
        sh.budget.removed(part);
        sh.refund(DISK_BLOCK);
        return Fetch::Stop;
    }
    let per_file = match item.kind {
        CopyKind::Manifest => MAX_TEXT_BYTES,
        _ if item.ranged => u64::MAX,
        _ => MAX_SEGMENT_BYTES,
    };
    let per_file = item.expected_len.map_or(per_file, |n| n.min(per_file));
    let remaining = sh
        .budget
        .ceiling()
        .saturating_sub(sh.written.load(Ordering::SeqCst));
    // Une lecture plafonnée par le plus haut du budget (et non par le plafond d'un fichier)
    // qui le dépasse arrête la copie.
    let by_budget = remaining < per_file;
    let cap = per_file.min(remaining);
    let mut last = 0u64;
    let got = client.get_to(&item.url, &mut file, cap, &sh.halt, &mut |received, _| {
        sh.add(i128::from(received) - i128::from(last));
        last = received;
        sh.report();
        true
    });
    let refused = got
        .as_ref()
        .ok()
        .and_then(|_| refused_body(item.kind, &file));
    // Le fichier reste ouvert, donc verrouillé, jusqu'à son nom final ; refermé, sa place est rendue.
    let fail = |r: Fetch| {
        drop(file);
        let _ = std::fs::remove_file(part);
        sh.budget.removed(part);
        sh.add(-i128::from(last));
        sh.refund(DISK_BLOCK);
        r
    };
    match got {
        Ok(_) => {
            if let Some(r) = refused {
                return fail(Fetch::Missing(r));
            }
            // Budget dépassé (par ce fichier ou un autre fil) : rien de plus n'est validé.
            if sh.over.load(Ordering::SeqCst) {
                let err = sh.no_space();
                let _ = fail(Fetch::Stop);
                return sh.fatal(err);
            }
            match place(dest, &path, part, replace, sh) {
                Placed::Done => {
                    sh.budget.kept(part);
                    Fetch::Done
                }
                Placed::NoSpace => {
                    let err = sh.no_space();
                    let _ = fail(Fetch::Stop);
                    sh.fatal(err)
                }
                Placed::Unusable(reason) => fail(Fetch::Missing(reason)),
                Placed::Io(e) => fail(local(e)),
            }
        }
        Err(e) => {
            if sh.over.load(Ordering::SeqCst) || (e.kind == NetErrorKind::TooLarge && by_budget) {
                let err = sh.no_space();
                let _ = fail(Fetch::Stop);
                return sh.fatal(err);
            }
            if cancel.load(Ordering::SeqCst) || sh.halt.load(Ordering::SeqCst) {
                return fail(Fetch::Stop);
            }
            if e.is_disk_full() {
                let err = sh.no_space();
                let _ = fail(Fetch::Stop);
                return sh.fatal(err);
            }
            if e.local_write().is_some() {
                return fail(Fetch::Missing(MissingReason::Unwritable));
            }
            let reason = match e.kind {
                NetErrorKind::TooLarge => MissingReason::TooLarge { limit: cap },
                k => MissingReason::Unreachable(k),
            };
            fail(Fetch::Missing(reason))
        }
    }
}

/// Nom neuf d'un fichier partiel (copie, téléchargement simple) : propre à l'application et à cet
/// appel, caché, reconnu par [`orphan_pid`] après un arrêt brutal.
fn part_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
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

/// Revue N1 (Ruling 38 de M8c) : retire, à la racine de `dest` (sans récursion), les `.part`
/// laissés par une copie interrompue (arrêt brutal) : ceux d'un processus qui n'est plus
/// vivant, ou d'un autre processus et vieux de plus de 24 h. Ceux du processus courant (copie
/// simultanée) ne sont jamais touchés, ni aucun fichier verrouillé ([`remove_free`]) ; un lien ou autre chose qu'un fichier ordinaire est
/// ignoré, jamais suivi. Au plus [`MAX_SWEPT_ENTRIES`] entrées examinées ; toute erreur est
/// ignorée. Place rendue au budget : aucune (fichiers hors du compte de la copie).
fn sweep_orphan_parts(dest: &Path) {
    sweep_parts(dest, Some(ORPHAN_AGE));
}

/// Au lancement de l'application (`NET.DL.01`, décision du porteur du 2026-12-26) : comme
/// au départ d'une copie, retire de `dir` (sans récursion) les fichiers partiels de l'application,
/// mais seulement ceux d'un processus disparu : l'âge ne décide pas. Un processus vivant au numéro
/// du nom est peut-être une autre instance qui télécharge : son fichier est gardé. Celui d'une
/// instance d'un autre poste ou d'un conteneur, que `/proc` ne montre pas, est verrouillé.
pub fn sweep_dead_parts(dir: &Path) {
    sweep_parts(dir, None);
}

/// `max_age` : âge au-delà duquel le `.part` d'un processus vivant est retiré ; `None` : jamais.
fn sweep_parts(dest: &Path, max_age: Option<Duration>) {
    let Ok(entries) = std::fs::read_dir(dest) else {
        return;
    };
    let me = std::process::id();
    let now = std::time::SystemTime::now();
    for entry in entries.take(MAX_SWEPT_ENTRIES).flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(orphan_pid) else {
            continue;
        };
        if pid == me {
            continue;
        }
        // `DirEntry::metadata` ne suit pas les liens.
        let Ok(md) = entry.metadata() else {
            continue;
        };
        if !md.is_file() {
            continue;
        }
        let age = md.modified().ok().and_then(|t| now.duration_since(t).ok());
        let old = max_age.is_some_and(|max| age.is_some_and(|a| a > max));
        if old || !alive(pid) {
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

/// Manifeste à écrire : chemin, texte, et original s'il diffère (`.orig`).
type Page<'a> = (PathBuf, std::borrow::Cow<'a, str>, Option<&'a [u8]>);

/// Exécute le plan sous `dest` (dossier existant, résolu une fois au départ :
/// [`resolve_destination`]) : parallèle (au plus `connections`), dans
/// `budget` (place occupée comptée par blocs du disque, permission demandée au fil des
/// écritures ; chaque lecture plafonnée au plus haut du budget), reprise (fichier présent de la
/// taille du serveur sauté), annulation qui garde les fichiers complets ; écrit en dernier
/// `<dest>/<manifest>.media-analyzer-origin` ; rend les absents. Au départ, les `.part` laissés
/// à la racine de `dest` par une copie interrompue (processus mort, ou autre processus et plus
/// de 24 h) sont retirés.
///
/// # Errors
/// `CopyError::Net` de genre `Cancelled` si `cancel` est levé (fichiers complets gardés, aucun
/// `.part`, pas de fichier d'origine) ; `NoSpace` au-delà du budget ou disque plein (fichiers
/// complets gardés) ; `Link` si le manifeste irait derrière un lien ; `Occupied` si une playlist
/// irait à la place d'un fichier étranger ou d'un dossier (jugé avant toute requête si le manifeste
/// n'a pas encore de fichier d'origine, et dans tous les cas après les segments, juste avant
/// l'écriture) ; `CopyError::Io` si une playlist ou l'origine ne peut être écrite ; `Location`,
/// avant toute requête et toute écriture, si un MPD ou une playlist ne peut pas être rangé là sans risque.
#[allow(clippy::too_many_lines)] // fils, surveillance et écritures finales
pub fn run_copy(
    client: &HttpClient,
    plan: &CopyPlan,
    dest: &Path,
    connections: usize,
    budget: &dyn CopyBudget,
    cancel: &AtomicBool,
    progress: &(dyn Fn(CopyProgress) + Sync),
) -> Result<CopyOutcome, CopyError> {
    // Résolue une fois : le contrôle, les écritures et le manifeste rendu partent du même chemin.
    let dest = &place::resolved(dest).map_err(CopyError::Io)?;
    check_locations(plan, dest)?;
    let manifest = dest.join(&plan.manifest);
    allowed_page(dest, &manifest)?;
    // Playlists dont le dossier mène ailleurs : ni écrites, ni désignées.
    let linked: HashMap<&Path, MissingReason> = plan
        .rewrites
        .iter()
        .map(|(r, _, _)| r.as_path())
        .filter_map(|r| Some((r, refusal(dest, &dest.join(r))?)))
        .collect();
    if !plan.replace && read_origin(&manifest).is_none() {
        foreign_pages(plan, dest, &linked)?;
    }
    let written: HashSet<&Path> = plan.rewrites.iter().map(|(r, _, _)| r.as_path()).collect();
    let fetch: Vec<(usize, &CopyItem)> = plan
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| !(i.kind == CopyKind::Manifest && written.contains(i.rel.as_path())))
        .collect();
    let sh = Shared {
        plan,
        done: AtomicU32::new(0),
        total: u32::try_from(plan.items.len()).unwrap_or(u32::MAX),
        bytes: AtomicU64::new(0),
        written: AtomicU64::new(0),
        budget,
        allowed: AtomicU64::new(budget.allow(0, GRANT_SLACK)),
        grow: Mutex::new(()),
        dirs: Mutex::new(()),
        halt: AtomicBool::new(false),
        over: AtomicBool::new(false),
        fatal: Mutex::new(None),
        replaced: AtomicU32::new(0),
        unverified: AtomicU32::new(0),
        head_failures: Mutex::new(HashMap::new()),
        progress,
    };
    // Revue N1 : `.part` d'une copie interrompue auparavant, avant tout fil.
    sweep_orphan_parts(dest);
    let next = AtomicUsize::new(0);
    let blocked = plan.items.iter().enumerate();
    let blocked = blocked.filter_map(|(i, x)| Some((i, linked.get(x.rel.as_path())?.clone())));
    let missing: Mutex<Vec<(usize, MissingReason)>> = Mutex::new(blocked.collect());
    let finished = AtomicBool::new(false);
    std::thread::scope(|s| {
        // Surveillance : l'annulation lève le jeton des lectures.
        s.spawn(|| {
            while !finished.load(Ordering::SeqCst) {
                if cancel.load(Ordering::SeqCst) {
                    sh.halt.store(true, Ordering::SeqCst);
                    break;
                }
                std::thread::sleep(WATCH);
            }
        });
        let workers: Vec<_> = (0..connections.max(1).min(fetch.len()))
            .map(|_| {
                s.spawn(|| {
                    loop {
                        if sh.halt.load(Ordering::SeqCst) || cancel.load(Ordering::SeqCst) {
                            break;
                        }
                        let k = next.fetch_add(1, Ordering::SeqCst);
                        let Some(&(i, item)) = fetch.get(k) else {
                            break;
                        };
                        match fetch_item(client, item, dest, cancel, &sh) {
                            Fetch::Done => {}
                            Fetch::Missing(r) => missing
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push((i, r)),
                            Fetch::Stop => break,
                        }
                        sh.done.fetch_add(1, Ordering::SeqCst);
                        sh.report();
                    }
                })
            })
            .collect();
        for w in workers {
            let _ = w.join();
        }
        finished.store(true, Ordering::SeqCst);
    });
    // Annulée : la permission rendue pendant la mesure de la place ne dit rien de la place.
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
    }
    if let Some(e) = sh
        .fatal
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        return Err(e);
    }
    // Revue N1 : des fils ont franchi le budget ensemble sans qu'aucun ne soit dans une lecture.
    if sh.over.load(Ordering::SeqCst) {
        return Err(sh.no_space());
    }
    // Contrôle final (revue S13) : chaque URI émise, résolue depuis l'emplacement `file://` de
    // sa playlist, ne désigne un fichier local que s'il est une ressource du plan.
    // Une ressource à l'emplacement inutilisable (lien, dossier…) n'est jamais désignée.
    let mut idx = missing.into_inner().unwrap_or_else(PoisonError::into_inner);
    idx.sort_unstable_by_key(|(i, _)| *i);
    let unusable: HashSet<usize> = idx
        .iter()
        .filter(|(_, r)| r.bars_place())
        .map(|(i, _)| *i)
        .collect();
    let root = std::path::absolute(dest).map_err(CopyError::Io)?;
    // Noms du plan empruntés (aucune copie des chemins), annulable (revue finale I-2).
    let mut rels: HashSet<&Path> = HashSet::with_capacity(plan.items.len());
    let mut barred: Vec<&Path> = Vec::new();
    let mut ticker = Ticker { n: 0, cancel };
    for (i, item) in plan.items.iter().enumerate() {
        if ticker.tick() {
            return Err(cancelled(&plan.origin));
        }
        if unusable.contains(&i) {
            barred.push(item.rel.as_path());
        } else {
            rels.insert(item.rel.as_path());
        }
    }
    let (names, unusable) = match plan.format {
        ManifestKind::Hls => (mpd::Names::default(), mpd::Names::default()),
        ManifestKind::Dash => (
            mpd::Names::new(rels.iter().copied(), cancel, &plan.origin)?,
            mpd::Names::new(barred.into_iter(), cancel, &plan.origin)?,
        ),
    };
    let allowed = Allowed {
        root: &root,
        rels,
        names,
        unusable,
    };
    let mut refused: Vec<Url> = Vec::new();
    let mut pages: Vec<Page<'_>> = Vec::new();
    // Une URI remplacée par `REFUSED_URI` grossit sa ligne au plus de quelques fois ; autant pour
    // chaque passage du contrôle.
    let mut confine_room = plan
        .rewrites
        .iter()
        .map(|(_, t, _)| t.len() as u64)
        .sum::<u64>()
        .saturating_mul(4)
        .saturating_add(4096)
        .saturating_mul(u64::from(MAX_CONFINE_PASSES));
    for (rel, text, orig) in &plan.rewrites {
        if linked.contains_key(rel.as_path()) {
            sh.done.fetch_add(1, Ordering::SeqCst);
            continue;
        }
        let path = root.join(rel);
        let r = confine(
            plan.format,
            text,
            &path,
            &allowed,
            &mut confine_room,
            cancel,
            &plan.origin,
        )?;
        refused.extend(r.refused);
        let text = r
            .text
            .map_or(std::borrow::Cow::Borrowed(text.as_str()), Into::into);
        let raw = plan.raw.get(rel).map(Vec::as_slice);
        let orig = raw.or((text != *orig).then_some(orig.as_bytes()));
        pages.push((path, text, orig));
    }
    // Revue S14 : playlists et `.orig` comptés dans le budget (par blocs du disque, dossiers
    // à créer compris) avant d'être écrits.
    let mut new_dirs: HashSet<PathBuf> = HashSet::new();
    for (path, _, _) in &pages {
        if let Some(p) = path.parent() {
            new_dirs.extend(missing_dirs(&root, p));
        }
    }
    let need: u64 = pages
        .iter()
        .map(|(_, t, o)| on_disk(t.len() as u64) + o.map_or(0, |o| on_disk(o.len() as u64)))
        .sum::<u64>()
        .saturating_add(DISK_BLOCK.saturating_mul(new_dirs.len() as u64));
    let written = sh.written.load(Ordering::SeqCst);
    let total = written.saturating_add(need);
    let limit = budget.allow(written, need);
    // Annulée pendant la mesure de la place : la permission rendue ne dit rien de la place.
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
    }
    if total > limit {
        return Err(CopyError::NoSpace {
            written: total,
            limit,
        });
    }
    for (path, text, orig) in &pages {
        if cancel.load(Ordering::SeqCst) {
            return Err(cancelled(&plan.origin));
        }
        // `.part`, manifeste et `.orig` : même dossier.
        allowed_page(&root, path)?;
        let orig_path = with_suffix(path, ORIG_SUFFIX);
        not_a_folder(path)?;
        not_a_folder(&orig_path)?;
        if !plan.replace {
            set_aside(path, text.as_bytes())?;
            // Sans `.orig` à écrire, le texte est celui reçu : un `.orig` identique ne perd rien.
            set_aside(&orig_path, orig.unwrap_or(text.as_bytes()))?;
        }
        write_replace(path, text.as_bytes(), Some(budget)).map_err(CopyError::Io)?;
        // Jamais le nom d'une ressource copiée (suffixe réservé, `RESERVED_SUFFIXES`).
        if let Some(orig) = orig {
            write_replace(&orig_path, orig, Some(budget)).map_err(CopyError::Io)?;
        } else {
            // `.orig` d'une copie précédente qui ne vaut plus.
            match std::fs::remove_file(&orig_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(CopyError::Io(e)),
            }
        }
        sh.done.fetch_add(1, Ordering::SeqCst);
        sh.report();
    }
    // Annulée pendant l'écriture des playlists : pas d'origine, la copie n'est pas finie.
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
    }
    let manifest = root.join(&plan.manifest);
    allowed_page(&root, &manifest)?;
    write_origin(
        &manifest,
        &CopyOrigin {
            url: plan.origin.clone(),
            live: plan.live,
            at: plan.at,
        },
    )
    .map_err(CopyError::Io)?;
    let mut out = MissingList {
        seen: plan.missing.iter().map(|m| fnv1a(m.url.as_str())).collect(),
        list: plan.missing.clone(),
        more: plan.missing_more,
    };
    // Une ressource à l'emplacement inutilisable a sa propre ligne, avec la vraie raison. Un modèle de
    // MPD (« seg-$Number$.m4s ») est reconnu au dossier de ses segments : derrière un lien, chacun a
    // sa ligne ; sinon un seul segment laissé en place le rend inutilisable, sa ligne dit pourquoi.
    let barred: HashMap<PathBuf, &MissingReason> = idx
        .iter()
        .filter(|(_, r)| r.bars_place())
        .map(|(i, r)| (root.join(&plan.items[*i].rel), r))
        .collect();
    let folders: HashMap<&Path, &MissingReason> = match plan.format {
        ManifestKind::Hls => HashMap::new(),
        ManifestKind::Dash => barred
            .iter()
            .filter_map(|(p, r)| Some((p.parent()?, *r)))
            .collect(),
    };
    for url in refused {
        let path = url.to_file_path().unwrap_or_default();
        if barred.contains_key(&path) {
            continue;
        }
        match path.parent().and_then(|d| folders.get(d)) {
            Some(MissingReason::Link { path: link, .. }) if path.starts_with(link) => {}
            Some(reason) => out.push(url, (*reason).clone()),
            None => out.push(url, MissingReason::Refused),
        }
    }
    for (i, reason) in idx {
        out.push(plan.items[i].url.clone(), reason);
    }
    Ok(CopyOutcome {
        manifest,
        missing: out.list,
        missing_more: out.more,
        live: plan.live,
        online: plan.online,
        replaced: sh.replaced.load(Ordering::SeqCst),
        unverified: sh.unverified.load(Ordering::SeqCst),
    })
}

/// Écrit l'origine (UTF-8 : URL, puis `live` ou `vod`, puis, pour un MPD en direct, l'heure de la
/// copie en nanosecondes depuis 1970) à côté de `manifest`.
///
/// # Errors
/// Celles de l'écriture.
pub fn write_origin(manifest: &Path, origin: &CopyOrigin) -> std::io::Result<()> {
    let kind = if origin.live { "live" } else { "vod" };
    let at = origin
        .at
        .map_or(String::new(), |t| format!("{}\n", t.unix_ns));
    write_replace(
        &with_suffix(manifest, ORIGIN_SUFFIX),
        format!("{}\n{kind}\n{at}", origin.url).as_bytes(),
        None,
    )
}

/// `<nom>.orig` de la playlist locale `playlist`, gardé par la copie quand elle l'a réécrite :
/// fichier ordinaire (jamais un lien), dont le chemin réel est dans le dossier `root` de la
/// copie ; `None` sinon.
#[must_use]
pub fn original_path(playlist: &Path, root: &Path) -> Option<PathBuf> {
    let path = with_suffix(playlist, ORIG_SUFFIX);
    if !std::fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let real = std::fs::canonicalize(&path).ok()?;
    let root = std::fs::canonicalize(root).ok()?;
    real.starts_with(&root).then_some(real)
}

/// Texte d'origine (`<nom>.orig`) de la playlist locale `playlist` ([`original_path`] : dans
/// `root`, fichier ordinaire), lecture bornée à [`MAX_TEXT_BYTES`] ; `None` s'il est absent,
/// hors de `root`, illisible ou trop grand.
#[must_use]
pub fn read_original(playlist: &Path, root: &Path) -> Option<String> {
    let path = original_path(playlist, root)?;
    let mut bytes = Vec::new();
    File::open(&path)
        .ok()?
        .take(MAX_TEXT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_TEXT_BYTES {
        return None;
    }
    // Un MPD garde ses octets d'origine, dans leur encodage.
    let text = ma_dash::is_mpd(&bytes).then(|| ma_dash::decode(&bytes).ok());
    if let Some(text) = text.flatten() {
        return Some(text.into_owned());
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Origine de la copie dont `manifest` est le manifeste local : lecture bornée à 4 Kio ;
/// `None` si absente, illisible, ou si l'URL n'est pas `http(s)`.
#[must_use]
pub fn read_origin(manifest: &Path) -> Option<CopyOrigin> {
    let mut bytes = Vec::new();
    File::open(with_suffix(manifest, ORIGIN_SUFFIX))
        .ok()?
        .take(ORIGIN_MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let url = Url::parse(lines.next()?.trim()).ok().filter(web)?;
    let live = match lines.next()?.trim() {
        "live" => true,
        "vod" => false,
        _ => return None,
    };
    let unix_ns = lines.next().and_then(|l| l.trim().parse().ok());
    let at = unix_ns.map(|unix_ns| MpdTime { unix_ns });
    Some(CopyOrigin { url, live, at })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revue I1/S17 : un original n'est lu que dans le dossier de la copie, jamais à travers un
    /// lien, au plus `MAX_TEXT_BYTES`.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn original_confined_to_the_copy_and_bounded() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let inside = root.path().join("master.m3u8");
        std::fs::write(with_suffix(&inside, ORIG_SUFFIX), "#EXTM3U\n").unwrap();
        assert_eq!(
            read_original(&inside, root.path()).as_deref(),
            Some("#EXTM3U\n")
        );
        // Hors du dossier de la copie : jamais lu.
        let far = outside.path().join("x.m3u8");
        std::fs::write(with_suffix(&far, ORIG_SUFFIX), "#EXTM3U\n").unwrap();
        assert_eq!(original_path(&far, root.path()), None);
        let escaping = root
            .path()
            .join("..")
            .join(outside.path().file_name().unwrap())
            .join("x.m3u8");
        assert_eq!(read_original(&escaping, root.path()), None);
        // Lien vers un fichier extérieur : refusé.
        let link = root.path().join("link.m3u8");
        std::os::unix::fs::symlink(
            with_suffix(&far, ORIG_SUFFIX),
            with_suffix(&link, ORIG_SUFFIX),
        )
        .unwrap();
        assert_eq!(original_path(&link, root.path()), None);
        // Plus grand que `MAX_TEXT_BYTES` : refusé (fichier creux).
        let big = root.path().join("big.m3u8");
        let f = File::create(with_suffix(&big, ORIG_SUFFIX)).unwrap();
        f.set_len(MAX_TEXT_BYTES + 1).unwrap();
        assert!(original_path(&big, root.path()).is_some());
        assert_eq!(read_original(&big, root.path()), None);
        // Absent.
        assert_eq!(
            original_path(&root.path().join("none.m3u8"), root.path()),
            None
        );
    }

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn classify_relative_and_absolute() {
        let pl = u("http://h.test/a/b/index.m3u8");
        let c = |w: &str| classify(w, &pl, &pl, false).0;
        assert_eq!(c("seg.ts"), Class::Keep);
        assert_eq!(c("../c/seg.ts"), Class::Keep);
        assert_eq!(
            c("http://h.test/a/b/seg.ts"),
            Class::Rewrite("seg.ts".into())
        );
        assert_eq!(c("/x/seg.ts"), Class::Rewrite("../../x/seg.ts".into()));
        assert_eq!(
            c("//o.test:81/seg.ts"),
            Class::Rewrite("../../../o.test:81/seg.ts".into())
        );
        assert_eq!(c("../../../x.ts"), Class::Refused);
        assert_eq!(c("file:///etc/passwd"), Class::Refused);
        assert_eq!(
            c("http://h.test/a/b/a:b.ts"),
            Class::Rewrite("./a:b.ts".into())
        );
        // Requête : nom distinct, déterministe.
        let q = c("./seg.ts?tok=1");
        assert_eq!(q, Class::Rewrite(format!("seg~{:016x}.ts", fnv1a("tok=1"))));
        assert_eq!(c("seg.ts?tok=1#f"), q);
        // URI distante : rendue absolue ; seul `file:` est refusé.
        let r = |w: &str| classify(w, &pl, &pl, true).0;
        assert_eq!(
            r("../k.bin"),
            Class::Rewrite("http://h.test/a/k.bin".into())
        );
        assert_eq!(r("skd://key-id"), Class::Keep);
        assert_eq!(r("data:text/plain,abc"), Class::Keep);
        assert_eq!(r("file:///etc/passwd"), Class::Refused);
        // Refus par défaut (S13) : URI qui ne se résout pas, URI trop longue.
        for w in ["///etc/passwd", "///%20/../etc/passwd"] {
            assert_eq!(c(w), Class::Refused, "{w}");
            assert_eq!(r(w), Class::Refused, "{w}");
            assert_eq!(
                classify(w, &pl, &pl, false).1.scheme(),
                "media-analyzer-refused"
            );
        }
        let long = format!("{}.ts", "a".repeat(MAX_URI_BYTES));
        assert_eq!(c(&long), Class::Refused);
        assert_eq!(
            classify(&long, &pl, &pl, false).1.as_str().len(),
            REFUSED_URI.len() + REFUSED_SHOWN_BYTES
        );
        // Suffixes réservés (S12) : marqués, en tout segment.
        assert_eq!(
            safe_rel(&u("http://h.test/a.part/v.m3u8.orig")),
            Some(PathBuf::from("h.test/a.part~/v.m3u8.orig~"))
        );
        assert_eq!(c("x.ts.part"), Class::Rewrite("x.ts.part~".into()));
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

    #[test]
    fn commit_never_follows_or_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.ts.part");
        std::fs::write(&part, b"x").unwrap();
        // Un dossier à la place de la ressource : emplacement inutilisable.
        std::fs::create_dir(dir.path().join("a.ts")).unwrap();
        assert!(!commit(&part, &dir.path().join("a.ts")).unwrap());
        assert!(!part.exists());
        // Un `.part` lien vers un fichier extérieur : jamais suivi, laissé.
        let outside = dir.path().join("dehors");
        std::fs::write(&outside, b"garde").unwrap();
        let link = dir.path().join("b.ts.part");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        write_replace(&dir.path().join("b.ts"), b"neuf", None).unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"garde");
        assert!(is_link(&link));
    }

    /// Revue N1 : une lecture finie alors que le budget est déjà franchi (par un autre fil) n'est
    /// jamais validée : `NoSpace`, rien sous son nom.
    #[test]
    fn nothing_committed_once_over_budget() {
        let srv = tempfile::tempdir().unwrap();
        std::fs::write(srv.path().join("s.ts"), [0x47u8; 188]).unwrap();
        let server = ma_testkit::http::TestServer::start(srv.path().to_path_buf());
        let url = server.url("s.ts");
        let item = CopyItem {
            url: url.clone(),
            rel: safe_rel(&url).unwrap(),
            expected_len: None,
            kind: CopyKind::Segment,
            ranged: false,
        };
        let plan = CopyPlan {
            replace: false,
            reps: Vec::new(),
            online: 0,
            xlinks: 0,
            raw: HashMap::new(),
            at: None,
            format: ManifestKind::Hls,
            items: vec![item.clone()],
            rewrites: Vec::new(),
            estimate_bytes: 0,
            live: false,
            manifest: item.rel.clone(),
            origin: url,
            missing: Vec::new(),
            missing_more: 0,
            variants: Vec::new(),
        };
        let sh = Shared {
            plan: &plan,
            done: AtomicU32::new(0),
            total: 1,
            bytes: AtomicU64::new(0),
            written: AtomicU64::new(0),
            budget: &(1u64 << 20),
            allowed: AtomicU64::new(1 << 20),
            grow: Mutex::new(()),
            dirs: Mutex::new(()),
            halt: AtomicBool::new(false),
            over: AtomicBool::new(true),
            fatal: Mutex::new(None),
            replaced: AtomicU32::new(0),
            unverified: AtomicU32::new(0),
            head_failures: Mutex::new(HashMap::new()),
            progress: &|_| {},
        };
        let dest = tempfile::tempdir().unwrap();
        let client = HttpClient::new(ma_net::HttpConfig::default()).unwrap();
        let r = fetch_item(&client, &item, dest.path(), &AtomicBool::new(false), &sh);
        assert!(matches!(r, Fetch::Stop));
        assert!(matches!(
            sh.fatal.lock().unwrap().take(),
            Some(CopyError::NoSpace { .. })
        ));
        // Ni fichier, ni `.part`, ni dossier : la destination est vide, et sa place rendue.
        assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
        assert_eq!(sh.written.load(Ordering::SeqCst), 0);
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

        sweep_orphan_parts(dest.path());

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

    /// Tâche 17, tour 2 : un corps que la copie ne peut pas relire (descripteur en écriture seule)
    /// est refusé, jamais pris pour un média.
    #[ma_trace::covers("NET.DL.02", "NET.DL.03")]
    #[test]
    fn unreadable_body_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut f = File::create(dir.path().join("x")).unwrap();
        f.write_all(b"#EXTM3U\n").unwrap();
        assert!(head_of(&f).is_err());
        for kind in [CopyKind::Segment, CopyKind::Init] {
            assert_eq!(refused_body(kind, &f), Some(MissingReason::Unwritable));
        }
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
        sweep_orphan_parts(dest.path());
        assert!(dead.exists() && alive.exists());
        drop((dead_lock, alive_lock));
        sweep_dead_parts(dest.path());
        assert!(!dead.exists() && alive.exists());
        sweep_orphan_parts(dest.path());
        assert!(!alive.exists());
    }

    /// Revue N3 (Ruling 38 de M8c) : un fil dont la validation échoue retire ses dossiers sans
    /// jamais faire échouer un autre fil qui écrit dans le même dossier.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn dirs_race_never_spurious() {
        let url = Url::parse("http://h.test/a.ts").unwrap();
        let plan = CopyPlan {
            replace: false,
            reps: Vec::new(),
            online: 0,
            xlinks: 0,
            raw: HashMap::new(),
            at: None,
            format: ManifestKind::Hls,
            items: Vec::new(),
            rewrites: Vec::new(),
            estimate_bytes: 0,
            live: false,
            manifest: PathBuf::from("h.test/a.ts"),
            origin: url,
            missing: Vec::new(),
            missing_more: 0,
            variants: Vec::new(),
        };
        let sh = Shared {
            plan: &plan,
            done: AtomicU32::new(0),
            total: 0,
            bytes: AtomicU64::new(0),
            written: AtomicU64::new(0),
            budget: &(1u64 << 40),
            allowed: AtomicU64::new(1 << 40),
            grow: Mutex::new(()),
            dirs: Mutex::new(()),
            halt: AtomicBool::new(false),
            over: AtomicBool::new(false),
            fatal: Mutex::new(None),
            replaced: AtomicU32::new(0),
            unverified: AtomicU32::new(0),
            head_failures: Mutex::new(HashMap::new()),
            progress: &|_| {},
        };
        let dest = tempfile::tempdir().unwrap();
        let dest = dest.path();
        for round in 0..50 {
            // Un seul dossier à créer : la fenêtre où A l'a créé sans l'avoir retiré est large.
            std::fs::create_dir(dest.join(format!("r{round}"))).unwrap();
            let dir = dest.join(format!("r{round}/c"));
            let stop = AtomicBool::new(false);
            let start = std::sync::Barrier::new(2);
            std::thread::scope(|s| {
                // Fil A : sa validation échoue sans cesse (`.part` absent), il retire ses
                // dossiers à chaque fois.
                s.spawn(|| {
                    let gone = dest.join(format!("absent-{round}.part"));
                    start.wait();
                    while !stop.load(Ordering::SeqCst) {
                        let r = place(dest, &dir.join("a.ts"), &gone, false, &sh);
                        assert!(matches!(r, Placed::Io(_)));
                        std::thread::yield_now();
                    }
                });
                // Fil B : écrit un fichier dans le même dossier, puis le retire (le dossier
                // redevient vide, A peut de nouveau le retirer), 200 fois.
                let part = dest.join(format!("b-{round}.part"));
                let file = dir.join("b.ts");
                start.wait();
                let mut r = Placed::Done;
                for _ in 0..200 {
                    std::fs::write(&part, b"b").unwrap();
                    r = place(dest, &file, &part, false, &sh);
                    if !matches!(r, Placed::Done) {
                        break;
                    }
                    assert_eq!(std::fs::read(&file).unwrap(), b"b");
                    std::fs::remove_file(&file).unwrap();
                }
                stop.store(true, Ordering::SeqCst);
                match r {
                    Placed::Done => {}
                    Placed::Io(e) => panic!("tour {round} : {e}"),
                    Placed::NoSpace | Placed::Unusable(_) => panic!("tour {round}"),
                }
            });
        }
    }

    /// Revue finale I-2 : la construction de la table du plan (20 000 segments) s'arrête à
    /// l'annulation, en moins de 500 ms, et la réécriture contre le plan ne copie aucun nom.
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
        let cancel = AtomicBool::new(true);
        let mut b = Builder::new(PlanLimits::default());
        let t0 = std::time::Instant::now();
        let r = b.media(&base, &base, (text.clone(), None), &m, &cancel);
        assert!(matches!(r, Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled));
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
        // Sans annulation : la table est faite, chaque nom retrouvé par l'index.
        let cancel = AtomicBool::new(false);
        let mut b = Builder::new(PlanLimits::default());
        b.media(&base, &base, (text, None), &m, &cancel).unwrap();
        assert_eq!(b.items.len(), 20_001);
        for i in [0, 1, 9_999, 20_000] {
            assert_eq!(b.find(&b.items[i].rel.clone()), Some(i));
        }
        let rewrites = b.finish(&cancel).unwrap();
        assert_eq!(rewrites.len(), 1);
        assert_eq!(rewrites[0].1, rewrites[0].2, "copie octet pour octet");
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

    #[test]
    fn origin_round_trip_and_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("master.m3u8");
        assert_eq!(read_origin(&m), None);
        let o = CopyOrigin {
            at: None,
            url: u("http://user:pw@h.test/master.m3u8"),
            live: true,
        };
        write_origin(&m, &o).unwrap();
        assert_eq!(read_origin(&m), Some(o));
        std::fs::write(with_suffix(&m, ORIGIN_SUFFIX), "file:///etc/passwd\nvod\n").unwrap();
        assert_eq!(read_origin(&m), None);
    }

    // --- Extracteur d'URI par format (M8d, Tâche 17a) ---

    /// Réécriture HLS de M8c, gardée telle quelle : témoin de [`hls_rewrite_unchanged`].
    fn m8c_rewrite(text: &str, base: &Url, stored: &Url) -> Option<String> {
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
                return tag_attributes(body)
                    .into_iter()
                    .filter(|a| a.name == "URI")
                    .map(|a| (a.value, remote))
                    .collect();
            }
            let start = t.as_ptr() as usize - body.as_ptr() as usize;
            vec![(start..start + t.len(), false)]
        }
        let (mut out, mut changed) = (String::new(), false);
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\n', '\r']);
            let mut at = 0;
            for (range, remote) in uri_spans(body) {
                if range.start < at {
                    continue;
                }
                let by = match classify(&body[range.clone()], base, stored, remote).0 {
                    Class::Keep => continue,
                    Class::Rewrite(s) => s,
                    Class::Refused => REFUSED_URI.to_string(),
                };
                out.push_str(&body[at..range.start]);
                out.push_str(&by);
                at = range.end;
                changed = true;
            }
            out.push_str(&line[at..]);
        }
        changed.then_some(out)
    }

    /// Playlists du corpus HLS (telles quelles, à URI absolues, à racine absolue, d'un autre hôte,
    /// en CRLF) : réécrites comme en M8c, octet pour octet.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn hls_rewrite_unchanged() {
        let base = u("http://h.test/a/b/index.m3u8");
        let elsewhere = u("http://o.test:81/z/final.m3u8");
        let mut dirs = vec![ma_testkit::corpus_dir()];
        let (mut n, mut changed) = (0, 0);
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "m3u8") {
                    continue;
                }
                n += 1;
                let text = std::fs::read_to_string(&p).unwrap();
                let prefixed = |prefix: &str| -> String {
                    text.lines()
                        .map(|l| {
                            if l.is_empty() || l.starts_with('#') {
                                format!("{}\n", l.replace("URI=\"", &format!("URI=\"{prefix}")))
                            } else {
                                format!("{prefix}{l}\n")
                            }
                        })
                        .collect()
                };
                for t in [
                    text.clone(),
                    prefixed("http://h.test/a/b/"),
                    prefixed("/x/"),
                    prefixed("//o.test:81/c d/"),
                    prefixed("../../../../"),
                    text.replace('\n', "\r\n"),
                ] {
                    for final_url in [&base, &elsewhere] {
                        let mut room = u64::MAX;
                        let got = rewrite_at(
                            ManifestKind::Hls,
                            &t,
                            final_url,
                            &base,
                            None,
                            &mut room,
                            &AtomicBool::new(false),
                        )
                        .unwrap()
                        .text;
                        assert_eq!(got, m8c_rewrite(&t, final_url, &base), "{}", p.display());
                        changed += usize::from(got.is_some());
                    }
                }
            }
        }
        assert!(n >= 10 && changed > n, "{n} {changed}");
    }

    /// URI distantes hors de l'attribut `URI` : rendues absolues, refusées si elles désignent un
    /// fichier (P13) ; le même attribut d'une autre balise n'est pas touché.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn server_uri_and_asset_remote() {
        let base = u("http://h.test/a/master.m3u8");
        let text = concat!(
            "#EXTM3U\n",
            "#EXT-X-CONTENT-STEERING:SERVER-URI=\"/steer?v=1\",PATHWAY-ID=\"P\"\n",
            "#EXT-X-DATERANGE:ID=\"1\",X-ASSET-URI=\"file:///etc/passwd\",X-ASSET-LIST=\"l.json\"\n",
            "#EXT-X-DATERANGE:ID=\"2\",X-ASSET-URI=\"https://ad.test/a.m3u8\",X-ASSET-LIST=\"FILE:/x\"\n",
            "#EXT-X-DATERANGE:ID=\"3\",SERVER-URI=\"s\"\n",
        );
        assert_eq!(
            rewrite_playlist(text, &base).unwrap(),
            concat!(
                "#EXTM3U\n",
                "#EXT-X-CONTENT-STEERING:SERVER-URI=\"http://h.test/steer?v=1\",PATHWAY-ID=\"P\"\n",
                "#EXT-X-DATERANGE:ID=\"1\",X-ASSET-URI=\"media-analyzer-refused:\",X-ASSET-LIST=\"http://h.test/a/l.json\"\n",
                "#EXT-X-DATERANGE:ID=\"2\",X-ASSET-URI=\"https://ad.test/a.m3u8\",X-ASSET-LIST=\"media-analyzer-refused:\"\n",
                "#EXT-X-DATERANGE:ID=\"3\",SERVER-URI=\"s\"\n",
            )
        );
    }
}
