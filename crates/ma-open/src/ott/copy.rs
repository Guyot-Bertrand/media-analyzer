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
//! - **Refus** (Ruling 11 de M8a, point d'attention 7), par défaut : une URI de ressource
//!   copiée qui désigne un fichier local (`file:`, tout schéma autre que `http(s)`), une URI
//!   relative qui remonte au-dessus de la racine du serveur (`../../x.ts`), une URI qui ne se
//!   résout pas contre l'URL de sa playlist (`///etc/passwd`), ou plus longue que
//!   [`MAX_URI_BYTES`], n'est jamais téléchargée : elle est comptée absente et sa ligne reçoit
//!   [`REFUSED_URI`]. Une URI qui reste distante n'est refusée que si elle désigne un fichier
//!   (`file:`) ou ne se résout pas. Contrôle final avant écriture : chaque URI émise, résolue
//!   depuis l'emplacement `file://` de sa playlist copiée, ne désigne un fichier local que s'il
//!   est une ressource du plan sous la destination ; sinon, refusée. Aucun chemin local ne sort
//!   de la destination.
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
//!   s'arrête au-delà ([`CopyError::NoSpace`]), fichiers complets gardés. Un fichier présent (de la taille attendue
//!   si elle est connue ; un fichier complet n'existe que par validation atomique) est sauté
//!   (reprise) ; une annulation garde les fichiers complets et supprime les `.part` ; un segment
//!   absent (4xx, échec après reprises, au-delà du plafond d'un segment) est noté et la copie
//!   continue. Les playlists (et leurs `.orig`), comptées dans le budget d'octets, sont écrites
//!   ensuite, puis, en dernier, l'origine
//!   `<manifeste local>.media-analyzer-origin` ([`write_origin`]) : une copie annulée n'en a pas.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ma_hls::{MediaPlaylist, Playlist, RenditionKind, Uri, tag_attributes};
use ma_io::NetErrorKind;
use ma_net::download::{Linked, link_new};
use ma_net::{HttpClient, MAX_TEXT_BYTES, NetError};
use url::Url;

mod mpd;

use super::{
    MAX_MANIFEST_SEGMENTS, MAX_MANIFEST_TEXT_BYTES, MAX_MEDIA_PLAYLISTS, MAX_SEGMENT_BYTES,
    NET_CONNECTIONS,
};

/// Suffixe du fichier d'origine : `<manifeste local>.media-analyzer-origin`.
pub const ORIGIN_SUFFIX: &str = ".media-analyzer-origin";

/// URI écrite à la place d'une URI refusée : un schéma qu'aucun résolveur n'ouvre (la ressource
/// est absente de la copie ; l'URI d'origine reste lisible dans `<nom>.orig`).
pub const REFUSED_URI: &str = "media-analyzer-refused:";

/// Suffixe d'un fichier en cours d'écriture.
const PART_SUFFIX: &str = ".part";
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
/// Octets lus en tête d'un segment pour reconnaître une playlist ou un MPD.
const SNIFF_BYTES: u64 = 512;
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
}

impl CopyPlan {
    /// Le manifeste local ([`Self::manifest`]) sera réécrit par la copie (texte à écrire
    /// différent du texte reçu) : il n'est pas copié octet pour octet.
    #[must_use]
    pub fn manifest_rewritten(&self) -> bool {
        self.rewrites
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
    /// Emplacement local inutilisable (dossier, lien, autre fichier).
    Unwritable,
    /// Playlist illisible (pas une playlist média HLS).
    Unreadable,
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
        if RESERVED_SUFFIXES.iter().any(|x| name.ends_with(x)) {
            name.push(RESERVED_MARK);
            written.push(RESERVED_MARK);
        }
        out.push((name, written));
    }
    (out.len() >= 2).then_some(out)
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
/// (`None` : gardée) ; `None` si rien ne change. Sortie bornée par `room` ([`Output`]),
/// `ManifestBudget` au-delà de [`MAX_URI_SPANS`] URI sur une ligne ; `cancel` observé toutes les
/// [`CANCEL_EVERY`] lignes ou URI. Un MPD passe par [`mpd::rewrite`] et [`mpd::confine`].
fn map_uris(
    text: &str,
    room: &mut u64,
    cancel: &AtomicBool,
    on_cancel: &Url,
    mut decide: impl FnMut(&str, bool) -> Option<String>,
) -> Result<Option<String>, CopyError> {
    let mut out = Output::new(text, room);
    let mut ticker = Ticker { n: 0, cancel };
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if ticker.tick() {
            return Err(cancelled(on_cancel));
        }
        let body = line.trim_end_matches(['\n', '\r']);
        for span in spans(ManifestKind::Hls, body, cancel, on_cancel)? {
            if ticker.tick() {
                return Err(cancelled(on_cancel));
            }
            let range = start + span.range.start..start + span.range.end;
            if range.start < out.at {
                continue;
            }
            if let Some(by) = decide(&text[range.clone()], span.remote) {
                out.replace(&range, &by)?;
            }
        }
        start += line.len();
        out.keep(start)?;
    }
    out.finish()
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
    let text = map_uris(text, room, cancel, stored, |written, remote| {
        let (mut class, resolved) = classify(written, base, stored, remote);
        if let Some(p) = planned
            && !remote
            && class != Class::Refused
        {
            let in_plan = safe_rel(&resolved)
                .and_then(|r| (p.url_of)(&r).cloned())
                .is_some_and(|u| same_resource(&u, &resolved));
            if !in_plan {
                class = if Url::parse(written).is_ok() {
                    Class::Keep
                } else {
                    Class::Rewrite(resolved.to_string())
                };
            }
        }
        match class {
            Class::Keep => None,
            Class::Rewrite(s) => Some(s),
            Class::Refused => {
                refused.push(resolved);
                Some(REFUSED_URI.to_string())
            }
        }
    })?;
    Ok(Rewritten { text, refused })
}

/// Contrôle final d'une playlist écrite en `local` (chemin complet) : chaque URI émise, résolue
/// depuis l'emplacement `file://` de la playlist, se résout et ne désigne un fichier local que
/// s'il est une ressource du plan sous la destination (`allowed`, chemin complet) ; toute autre
/// reçoit [`REFUSED_URI`]. Rend le texte corrigé (`None` : inchangé) et les URL refusées. MPD :
/// [`mpd::confine`] (chaîne des `BaseURL`, modèles développés).
fn confine(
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
    let text = map_uris(text, room, cancel, origin, |written, _| {
        if written == REFUSED_URI {
            return None;
        }
        match base.join(written) {
            Ok(r) if r.scheme() != "file" => None,
            Ok(r) if r.to_file_path().is_ok_and(|p| allowed.file(&p)) => None,
            Ok(r) => {
                refused.push(r);
                Some(REFUSED_URI.to_string())
            }
            Err(_) => {
                refused.push(refused_url(written));
                Some(REFUSED_URI.to_string())
            }
        }
    })?;
    Ok(Rewritten { text, refused })
}

/// Texte d'une playlist (au plus [`MAX_TEXT_BYTES`]) et son URL finale.
fn fetch_text(
    client: &HttpClient,
    url: &Url,
    cancel: &AtomicBool,
) -> Result<(Url, String), NetError> {
    let (final_url, body) = client.get_final(url, None, MAX_TEXT_BYTES, cancel)?;
    Ok((final_url, String::from_utf8_lossy(&body).into_owned()))
}

/// Lecture d'une playlist : texte et URL finale, échec, ou non lue faute de budget.
enum Got {
    Text(Url, String),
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
                            let n = t.len() as u64;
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
        text: String,
    ) -> Result<bool, CopyError> {
        let Some(rel) = safe_rel(stored) else {
            self.missing(stored.clone(), MissingReason::Refused);
            return Ok(false);
        };
        if self.taken(stored, &rel, false) {
            return Ok(false);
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
        text: String,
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
fn parsed(got: Got) -> Result<(Url, String, MediaPlaylist), MissingReason> {
    match got {
        Got::Text(fb, t) => match ma_hls::parse(&t, &fb) {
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
/// `ManifestBudget` : playlists choisies au-delà du budget de lecture du manifeste.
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
    let (base, text) = fetch_text(client, master, cancel)?;
    let used = AtomicU64::new(text.len() as u64);
    let (pl, _) = ma_hls::parse(&text, &base)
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
    })
}

/// `path` suivi de `suffix`.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Fichier `.part` neuf : un `.part` existant (copie interrompue, lien) est retiré, puis créé
/// en exclusif (`O_EXCL` : jamais à travers un lien).
fn fresh_part(part: &Path) -> std::io::Result<File> {
    match std::fs::remove_file(part) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(part)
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
    let part = with_suffix(path, PART_SUFFIX);
    let r = fresh_part(&part)
        .and_then(|mut f| {
            if let Some(b) = budget {
                b.opened(&part, &f);
            }
            f.write_all(bytes)
        })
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

fn head_of(path: &Path) -> Vec<u8> {
    let mut head = Vec::new();
    if let Ok(f) = File::open(path) {
        let _ = f.take(SNIFF_BYTES).read_to_end(&mut head);
    }
    head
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
    progress: &'a (dyn Fn(CopyProgress) + Sync),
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
    /// Emplacement inutilisable (autre chose qu'un fichier ordinaire à sa place).
    Unusable,
    Io(std::io::Error),
}

/// Crée les dossiers manquants de `path` (comptés avant d'être créés) et y valide `part` ; un
/// échec retire les dossiers créés ici (vides seulement). Le tout sous le verrou des dossiers
/// (revue N3) : ni le transfert ni l'écriture du corps n'y sont.
fn place(dest: &Path, path: &Path, part: &Path, sh: &Shared<'_>) -> Placed {
    let _dirs = sh.dirs.lock().unwrap_or_else(PoisonError::into_inner);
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
    match commit(part, path) {
        Ok(true) => Placed::Done,
        Ok(false) => {
            remove_dirs(&made, sh);
            Placed::Unusable
        }
        Err(e) => {
            remove_dirs(&made, sh);
            Placed::Io(e)
        }
    }
}

/// Copie d'un fichier du plan. Le corps est écrit dans `part` (à la racine de la destination,
/// propre à la copie) ; les dossiers du fichier ne sont créés qu'une fois le corps reçu et
/// reconnu (revue finale I-1 : une ressource absente ne crée aucun dossier), puis le fichier est
/// validé ; tout ce qui a été créé pour un fichier qui n'aboutit pas est retiré.
#[allow(clippy::too_many_lines)] // un cas par issue d'un fichier
fn fetch_item(
    client: &HttpClient,
    item: &CopyItem,
    dest: &Path,
    part: &Path,
    cancel: &AtomicBool,
    sh: &Shared<'_>,
) -> Fetch {
    let path = dest.join(&item.rel);
    match std::fs::symlink_metadata(&path) {
        Ok(md) if md.is_file() && item.expected_len.is_none_or(|n| n == md.len()) => {
            sh.bytes.fetch_add(md.len(), Ordering::SeqCst);
            return Fetch::Done;
        }
        // Dossier, lien, autre chose : jamais suivi ni remplacé.
        Ok(md) if !md.is_file() => return Fetch::Missing(MissingReason::Unwritable),
        _ => {}
    }
    let local = |e: std::io::Error| {
        if disk_full(&e) {
            sh.fatal(sh.no_space())
        } else {
            // Emplacement inutilisable (un fichier tient lieu de dossier…) : ressource absente.
            Fetch::Missing(MissingReason::Unwritable)
        }
    };
    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(part)
    {
        Ok(f) => f,
        Err(e) => return local(e),
    };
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
    drop(file);
    let fail = |r: Fetch| {
        let _ = std::fs::remove_file(part);
        sh.budget.removed(part);
        sh.add(-i128::from(last));
        sh.refund(DISK_BLOCK);
        r
    };
    match got {
        Ok(_) => {
            if matches!(item.kind, CopyKind::Segment | CopyKind::Init)
                && is_manifest(&head_of(part))
            {
                return fail(Fetch::Missing(MissingReason::NotMedia));
            }
            // Budget dépassé (par ce fichier ou un autre fil) : rien de plus n'est validé.
            if sh.over.load(Ordering::SeqCst) {
                let err = sh.no_space();
                let _ = fail(Fetch::Stop);
                return sh.fatal(err);
            }
            match place(dest, &path, part, sh) {
                Placed::Done => {
                    sh.budget.kept(part);
                    Fetch::Done
                }
                Placed::NoSpace => {
                    let err = sh.no_space();
                    let _ = fail(Fetch::Stop);
                    sh.fatal(err)
                }
                Placed::Unusable => fail(Fetch::Missing(MissingReason::Unwritable)),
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

/// Préfixe des `.part` d'une copie, à la racine de la destination : propre à la copie (deux
/// copies simultanées vers la même destination ne se gênent pas), caché.
fn part_prefix() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{PART_PREFIX}{}-{nanos:x}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Début du nom des `.part` d'une copie ([`part_prefix`]).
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

/// Processus vivant (`/proc/<pid>`, Linux seul comme les paquets) ; ailleurs, supposé vivant
/// (seul l'âge décide).
fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        std::fs::symlink_metadata(format!("/proc/{pid}")).is_ok()
    } else {
        true
    }
}

/// Revue N1 (Ruling 38 de M8c) : retire, à la racine de `dest` (sans récursion), les `.part`
/// laissés par une copie interrompue (arrêt brutal) : ceux d'un processus qui n'est plus
/// vivant, ou d'un autre processus et vieux de plus de 24 h. Ceux du processus courant (copie
/// simultanée) ne sont jamais touchés ; un lien ou autre chose qu'un fichier ordinaire est
/// ignoré, jamais suivi. Au plus [`MAX_SWEPT_ENTRIES`] entrées examinées ; toute erreur est
/// ignorée. Place rendue au budget : aucune (fichiers hors du compte de la copie).
fn sweep_orphan_parts(dest: &Path) {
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
        let old = md
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > ORPHAN_AGE);
        if old || !alive(pid) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Exécute le plan sous `dest` (dossier existant) : parallèle (au plus `connections`), dans
/// `budget` (place occupée comptée par blocs du disque, permission demandée au fil des
/// écritures ; chaque lecture plafonnée au plus haut du budget), reprise (fichier présent de
/// taille attendue sauté), annulation qui garde les fichiers complets ; écrit en dernier
/// `<dest>/<manifest>.media-analyzer-origin` ; rend les absents. Au départ, les `.part` laissés
/// à la racine de `dest` par une copie interrompue (processus mort, ou autre processus et plus
/// de 24 h) sont retirés.
///
/// # Errors
/// `CopyError::Net` de genre `Cancelled` si `cancel` est levé (fichiers complets gardés, aucun
/// `.part`, pas de fichier d'origine) ; `NoSpace` au-delà du budget ou disque plein (fichiers
/// complets gardés) ; `CopyError::Io` si une playlist ou l'origine ne peut être écrite.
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
        progress,
    };
    // Revue N1 : `.part` d'une copie interrompue auparavant, avant tout fil.
    sweep_orphan_parts(dest);
    let next = AtomicUsize::new(0);
    let prefix = part_prefix();
    let missing: Mutex<Vec<(usize, MissingReason)>> = Mutex::new(Vec::new());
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
                        let part = dest.join(format!("{prefix}-{i}{PART_SUFFIX}"));
                        match fetch_item(client, item, dest, &part, cancel, &sh) {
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
    if let Some(e) = sh
        .fatal
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        return Err(e);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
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
        .filter(|(_, r)| *r == MissingReason::Unwritable)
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
    let mut pages: Vec<(PathBuf, std::borrow::Cow<'_, str>, &str)> = Vec::new();
    // Une URI remplacée par `REFUSED_URI` grossit sa ligne au plus de quelques fois.
    let mut confine_room = plan
        .rewrites
        .iter()
        .map(|(_, t, _)| t.len() as u64)
        .sum::<u64>()
        .saturating_mul(4)
        .saturating_add(4096);
    for (rel, text, orig) in &plan.rewrites {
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
        .map(|(_, t, o)| on_disk(t.len() as u64) + if t == o { 0 } else { on_disk(o.len() as u64) })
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
        write_replace(path, text.as_bytes(), Some(budget)).map_err(CopyError::Io)?;
        // Jamais le nom d'une ressource copiée (suffixe réservé, `RESERVED_SUFFIXES`).
        let orig_path = with_suffix(path, ORIG_SUFFIX);
        if text == orig {
            // `.orig` d'une copie précédente qui ne vaut plus.
            match std::fs::remove_file(&orig_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(CopyError::Io(e)),
            }
        } else {
            write_replace(&orig_path, orig.as_bytes(), Some(budget)).map_err(CopyError::Io)?;
        }
        sh.done.fetch_add(1, Ordering::SeqCst);
        sh.report();
    }
    // Annulée pendant l'écriture des playlists : pas d'origine, la copie n'est pas finie.
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
    }
    let manifest = root.join(&plan.manifest);
    write_origin(
        &manifest,
        &CopyOrigin {
            url: plan.origin.clone(),
            live: plan.live,
        },
    )
    .map_err(CopyError::Io)?;
    let mut out = MissingList {
        seen: plan.missing.iter().map(|m| fnv1a(m.url.as_str())).collect(),
        list: plan.missing.clone(),
        more: plan.missing_more,
    };
    for url in refused {
        out.push(url, MissingReason::Refused);
    }
    for (i, reason) in idx {
        out.push(plan.items[i].url.clone(), reason);
    }
    Ok(CopyOutcome {
        manifest,
        missing: out.list,
        missing_more: out.more,
        live: plan.live,
    })
}

/// Écrit l'origine (UTF-8, deux lignes : URL, puis `live` ou `vod`) à côté de `manifest`.
///
/// # Errors
/// Celles de l'écriture.
pub fn write_origin(manifest: &Path, origin: &CopyOrigin) -> std::io::Result<()> {
    let kind = if origin.live { "live" } else { "vod" };
    write_replace(
        &with_suffix(manifest, ORIGIN_SUFFIX),
        format!("{}\n{kind}\n", origin.url).as_bytes(),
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
    Some(CopyOrigin { url, live })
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
        // Un `.part` lien vers un fichier extérieur : retiré, jamais suivi.
        let outside = dir.path().join("dehors");
        std::fs::write(&outside, b"garde").unwrap();
        let link = dir.path().join("b.ts.part");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let mut f = fresh_part(&link).unwrap();
        f.write_all(b"neuf").unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"garde");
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
            progress: &|_| {},
        };
        let dest = tempfile::tempdir().unwrap();
        let client = HttpClient::new(ma_net::HttpConfig::default()).unwrap();
        let part = dest
            .path()
            .join(format!("{}-0{PART_SUFFIX}", part_prefix()));
        let r = fetch_item(
            &client,
            &item,
            dest.path(),
            &part,
            &AtomicBool::new(false),
            &sh,
        );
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

    /// Revue N3 (Ruling 38 de M8c) : un fil dont la validation échoue retire ses dossiers sans
    /// jamais faire échouer un autre fil qui écrit dans le même dossier.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn dirs_race_never_spurious() {
        let url = Url::parse("http://h.test/a.ts").unwrap();
        let plan = CopyPlan {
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
                        let r = place(dest, &dir.join("a.ts"), &gone, &sh);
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
                    r = place(dest, &file, &part, &sh);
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
                    Placed::NoSpace | Placed::Unusable => panic!("tour {round}"),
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
        let r = b.media(&base, &base, text.clone(), &m, &cancel);
        assert!(matches!(r, Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled));
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
        // Sans annulation : la table est faite, chaque nom retrouvé par l'index.
        let cancel = AtomicBool::new(false);
        let mut b = Builder::new(PlanLimits::default());
        b.media(&base, &base, text, &m, &cancel).unwrap();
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
        let r = map_uris(&text, &mut room, &cancel, &base, |w, _| {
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
        let r = map_uris(&line, &mut room, &AtomicBool::new(false), &base, |_, _| {
            Some(String::new())
        });
        assert!(matches!(r, Err(CopyError::ManifestBudget { .. })));
        // Le budget est décompté avant chaque ajout.
        let mut room = 10;
        let r = map_uris("a\n", &mut room, &AtomicBool::new(false), &base, |_, _| {
            Some("x".repeat(100))
        });
        assert!(matches!(r, Err(CopyError::ManifestBudget { .. })));
    }

    #[test]
    fn origin_round_trip_and_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("master.m3u8");
        assert_eq!(read_origin(&m), None);
        let o = CopyOrigin {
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

    /// Destination fictive des essais de MPD (rien n'y est écrit).
    const ROOT: &str = "/home/demo/copie";

    /// Réécriture d'un MPD demandé en `stored`, contre un plan des ressources `urls` (`None` :
    /// toutes admises).
    fn rewrite_mpd(
        text: &str,
        stored: &str,
        urls: Option<&[&str]>,
    ) -> Result<Rewritten, CopyError> {
        let stored = u(stored);
        let items: HashMap<PathBuf, Url> = urls
            .unwrap_or_default()
            .iter()
            .map(|s| u(s))
            .chain([stored.clone()])
            .map(|x| (safe_rel(&x).unwrap(), x))
            .collect();
        let lookup = |r: &Path| items.get(r);
        let keys: Vec<&str> = items.keys().map(|k| k.to_str().unwrap()).collect();
        let names = names(&keys);
        let mut room = u64::MAX;
        rewrite_at(
            ManifestKind::Dash,
            text,
            &stored,
            &stored,
            urls.map(|_| Planned {
                url_of: &lookup,
                names: &names,
            }),
            &mut room,
            &AtomicBool::new(false),
        )
    }

    fn names<'a>(rels: &[&'a str]) -> mpd::Names<'a> {
        mpd::Names::new(
            rels.iter().map(|r| Path::new(*r)),
            &AtomicBool::new(false),
            &u("http://h.test/"),
        )
        .unwrap()
    }

    /// Contrôle final d'un MPD rangé en `rel`, pour un plan des noms `rels`, dont `barred` sont
    /// inutilisables.
    fn confine_mpd(text: &str, rel: &str, rels: &[&str], barred: &[&str]) -> Rewritten {
        try_confine_mpd(text, rel, rels, barred).unwrap()
    }

    fn try_confine_mpd(
        text: &str,
        rel: &str,
        rels: &[&str],
        barred: &[&str],
    ) -> Result<Rewritten, CopyError> {
        let dest = Path::new(ROOT);
        let allowed = Allowed {
            root: dest,
            rels: rels.iter().chain([&rel]).map(Path::new).collect(),
            names: names(&[rels, &[rel]].concat()),
            unusable: names(barred),
        };
        let mut room = u64::MAX;
        confine(
            ManifestKind::Dash,
            text,
            &dest.join(rel),
            &allowed,
            &mut room,
            &AtomicBool::new(false),
            &u("http://h.test/x.mpd"),
        )
    }

    /// MPD d'une Period, d'un `AdaptationSet` et de deux Representations `v0` et `v1`.
    fn mpd_with(mpd: &str, period: &str, set: &str, v0: &str, v1: &str) -> String {
        format!(
            "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" mediaPresentationDuration=\"PT4S\">\n{mpd}\n<Period>\n{period}\n<AdaptationSet>\n{set}\n<Representation id=\"v0\" bandwidth=\"100\">{v0}</Representation>\n<Representation id=\"v1\" bandwidth=\"200\">{v1}</Representation>\n</AdaptationSet>\n</Period>\n</MPD>\n"
        )
    }

    const NUMBERED: &str = "<SegmentTemplate duration=\"2\" initialization=\"$RepresentationID$/init.mp4\" media=\"$RepresentationID$/$Number$.m4s\"/>";

    /// Ressources que désigne `text` lu en `at`, d'après le **modèle** (`ma_dash::parse`), qui ne
    /// doit rien à l'extracteur : inits, fichiers `SegmentBase`, 5 premiers segments.
    fn designated(text: &str, at: &Url) -> Vec<Url> {
        let (mpd, _) = ma_dash::parse(text.as_bytes(), at).unwrap();
        let mut segmenter = ma_dash::Segmenter::new(&mpd, at);
        let mut out = Vec::new();
        for (p, period) in (0u32..).zip(&mpd.periods) {
            for (s, set) in (0u32..).zip(&period.adaptation_sets) {
                for r in 0..u32::try_from(set.representations.len()).unwrap() {
                    let rep = ma_dash::RepRef {
                        period: p,
                        set: s,
                        rep: r,
                    };
                    let Ok(it) = segmenter.segments(rep) else {
                        continue;
                    };
                    out.extend(it.init().map(|(u, _)| u));
                    if it.base().is_some() {
                        out.push(it.base_url().clone());
                    }
                    out.extend(it.iter().take(5).map(|s| s.uri));
                }
            }
        }
        out
    }

    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn one_line_mpd_copied_as_is() {
        let text =
            std::fs::read_to_string(ma_testkit::corpus_file("dash_template_number")).unwrap();
        let one: String = text.lines().map(str::trim).collect::<Vec<_>>().join(" ");
        assert_eq!(one.lines().count(), 1);
        let at = u("http://h.test/a/manifest.mpd");
        let mut found = spans(ManifestKind::Dash, &one, &AtomicBool::new(false), &at).unwrap();
        assert_eq!(found.len(), 6, "URI vues sur la ligne");
        let first = found.remove(0);
        assert_eq!(&one[first.range.clone()], "init-$RepresentationID$.m4s");
        assert_eq!(
            first.template,
            Some(TemplateVars {
                rep_ids: vec!["0".into()],
                bandwidths: vec![1_000_000],
                doubtful: false,
            })
        );
        let planned = designated(&one, &at);
        let planned: Vec<&str> = planned.iter().map(Url::as_str).collect();
        for urls in [None, Some(&planned[..])] {
            let r = rewrite_mpd(&one, at.as_str(), urls).unwrap();
            assert_eq!((r.text, r.refused), (None, Vec::new()));
        }
    }

    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn absolute_baseurl_relative_same_line() {
        let text = mpd_with(
            "<BaseURL><![CDATA[http://cdn.test:81/x/]]><!--\n--></BaseURL>",
            "<BaseURL>\n  p/\n</BaseURL>",
            NUMBERED,
            "",
            "",
        );
        let planned = [
            "http://cdn.test:81/x/p/v0/init.mp4",
            "http://cdn.test:81/x/p/v0/1.m4s",
        ];
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&planned)).unwrap();
        assert_eq!(
            r.text.unwrap(),
            text.replace(
                "<![CDATA[http://cdn.test:81/x/]]><!--\n-->",
                "../../cdn.test:81/x/\n"
            ),
            "seule la valeur change, chaque ligne à sa place"
        );
        assert_eq!(r.refused, Vec::new());
        // Même hôte et même dossier : désigné par « ./ ».
        let text = mpd_with("<BaseURL>http://h.test/a/</BaseURL>", "", NUMBERED, "", "");
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
        assert_eq!(r.text.unwrap(), text.replace("http://h.test/a/", "./"));
    }

    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn xlink_kept_remote() {
        let text = mpd_with(
            "<Period xlink:href='next.xml?a=1&amp;b=2'/><Period xlink:href=\"urn:mpeg:dash:resolve-to-zero:2013\"/>",
            "",
            "",
            "",
            "",
        );
        let found = spans(
            ManifestKind::Dash,
            &text,
            &AtomicBool::new(false),
            &u("http://h.test/x"),
        )
        .unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|s| s.remote));
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
        assert_eq!(
            r.text.unwrap(),
            text.replace("next.xml?a=1", "http://h.test/a/next.xml?a=1"),
            "absolue, échappée une seule fois"
        );
    }

    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn per_element_budget() {
        let list = |n: usize| {
            mpd_with(
                "",
                "",
                "",
                &format!(
                    "<SegmentList><SegmentURL {}/><SegmentURL media=\"b\"/></SegmentList>",
                    "media=\"a\" ".repeat(n)
                ),
                "",
            )
        };
        let r = rewrite_mpd(&list(65), "http://h.test/a/m.mpd", None);
        assert!(
            matches!(
                r,
                Err(CopyError::ManifestBudget {
                    cause: BudgetCause::UrisPerElement,
                    ..
                })
            ),
            "{:?}",
            r.err()
        );
        let r = rewrite_mpd(&list(64), "http://h.test/a/m.mpd", None).unwrap();
        assert!(r.text.is_none());
    }

    /// `Representation@id` qui change le chemin une fois le modèle développé.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn unsafe_template_value_refused() {
        for id in [
            "..",
            ".",
            "a/../..",
            "..\\..",
            "%2e%2e",
            "&#9;..",
            "file:///etc",
        ] {
            let text = mpd_with(
                "",
                "",
                "<SegmentTemplate media=\"$RepresentationID$/s.m4s\" initialization=\"i.mp4\"/>",
                "",
                "",
            )
            .replace("id=\"v0\"", &format!("id=\"{id}\""));
            // `s.m4s` : ce que désigne « .. » depuis `a/b/` ; au plan, et pourtant refusé.
            let plan = ["h.test/a/s.m4s", "h.test/a/b/s.m4s", "h.test/a/b/i.mp4"];
            // L'`@id` qui se lit `file:` est refusé lui aussi.
            let want = text
                .replace("$RepresentationID$/s.m4s", REFUSED_URI)
                .replace("file:///etc", REFUSED_URI);
            let n = 1 + usize::from(id.starts_with("file:"));
            let c = confine_mpd(&text, "h.test/a/b/m.mpd", &plan, &[]);
            assert_eq!(c.text.as_deref(), Some(&*want), "{id}");
            assert_eq!(c.refused.len(), n);
            let urls = ["http://h.test/a/s.m4s", "http://h.test/a/b/i.mp4"];
            let r = rewrite_mpd(&text, "http://h.test/a/b/m.mpd", Some(&urls)).unwrap();
            assert_eq!(r.text.as_deref(), Some(&*want), "{id}");
        }
        // Un `@id` à caractères encodés désigne le fichier rangé sous son nom décodé.
        let text = mpd_with("", "", NUMBERED, "", "").replace("id=\"v0\"", "id=\"video 1\"");
        let plan = ["h.test/a/video 1/init.mp4", "h.test/a/video 1/7.m4s"];
        assert!(
            confine_mpd(&text, "h.test/a/m.mpd", &plan, &[])
                .text
                .is_none()
        );
    }

    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn location_file_refused() {
        for (value, refused) in [
            ("file:///etc/passwd", true),
            ("&#x46;ILE:/etc/passwd", true),
            ("//localhost/etc/passwd", true),
            ("next.mpd", true),
            // Une ressource du plan n'est pas une adresse distante.
            ("i.mp4", true),
            ("https://h.test/next.mpd", false),
        ] {
            for xml in [
                format!("<Location>{value}</Location>"),
                format!("<PatchLocation>{value}</PatchLocation>"),
                format!(
                    "<UTCTiming schemeIdUri='urn:mpeg:dash:utc:http-iso:2014' value='{value}'/>"
                ),
            ] {
                let text = mpd_with(&xml, "", "", "", "");
                let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
                let want = refused.then(|| text.replace(value, REFUSED_URI));
                assert_eq!(c.text, want, "{xml}");
            }
        }
    }

    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn baseurl_chain_confined() {
        let text = mpd_with(
            "",
            "<BaseURL>../../../etc/</BaseURL>",
            "<SegmentTemplate media=\"$RepresentationID$-$Number$.m4s\" initialization=\"http://h.test/a/i.mp4\"/>",
            // `i.mp4` : du plan depuis le dossier du MPD, pas à travers la chaîne.
            "<SegmentList><SegmentURL media=\"passwd\"/><SegmentURL media=\"i.mp4\"/></SegmentList>",
            "<BaseURL>x/</BaseURL>",
        );
        let want = text
            .replace("../../../etc/", REFUSED_URI)
            .replace("$RepresentationID$-$Number$.m4s", REFUSED_URI)
            .replace("passwd", REFUSED_URI)
            .replace("\"i.mp4\"", &format!("\"{REFUSED_URI}\""))
            .replace(">x/<", &format!(">{REFUSED_URI}<"));
        // Au-dessus de la racine du serveur : refusée dès la réécriture.
        for urls in [None, Some(&["http://h.test/a/i.mp4"][..])] {
            let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", urls).unwrap();
            assert_eq!(r.text.as_deref(), Some(&*want));
            let c = confine_mpd(&want, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
            assert!(c.text.is_none(), "rien de plus à refuser");
        }
        // Contrôle final seul, sur le texte forgé : même issue (deux dossiers sous la destination).
        let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
        assert_eq!(c.text.as_deref(), Some(&*want));
        assert_eq!(c.refused.len(), 5);
    }

    /// Une `BaseURL` de rechange n'est jamais copiée : locale, elle est refusée, même au plan.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn alternate_baseurl_never_local() {
        for (v, refused) in [("./", true), ("i.mp4", true), ("http://o.test/", false)] {
            let text = mpd_with(
                &format!("<BaseURL>./</BaseURL><BaseURL>{v}</BaseURL>"),
                "",
                "",
                "",
                "",
            );
            let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
            let want = refused.then(|| {
                text.replace(
                    &format!("{v}</BaseURL>\n"),
                    &format!("{REFUSED_URI}</BaseURL>\n"),
                )
            });
            assert_eq!(c.text, want, "{v}");
        }
    }

    /// Modèles à réécrire : requête, `$` du serveur, chemin absolu ; et ceux qu'aucun chemin
    /// relatif ne peut dire, laissés distants.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn templates_rewritten_or_left_remote() {
        let at = "http://h.test/a/m.mpd";
        let one = |base: &str, media: &str, urls: &[&str]| -> String {
            let set = format!("<BaseURL>{base}</BaseURL><SegmentTemplate media=\"{media}\"/>");
            let text = mpd_with("", "", &set, "", "");
            let r = rewrite_mpd(&text, at, Some(urls)).unwrap();
            assert!(r.refused.is_empty(), "{:?}", r.refused);
            let out = r.text.unwrap_or(text);
            let i = out.find("media=\"").unwrap() + 7;
            out[i..].split('"').next().unwrap().to_owned()
        };
        let tag = format!("~{:016x}", fnv1a("tok=a%2Fb&x"));
        assert_eq!(
            one(
                "./",
                "s_$RepresentationID$_$Number%05d$.m4s?tok=a%2Fb&amp;x",
                &["http://h.test/a/s_v0_00007.m4s?tok=a%2Fb&x"]
            ),
            format!("s_$RepresentationID$_$Number%05d${tag}.m4s")
        );
        // `$` littéral du chemin du serveur : doublé dans le modèle.
        assert_eq!(
            one(
                "http://h.test/p$q/",
                "/p$$q/$Time$'.m4s",
                &["http://h.test/p$q/12'.m4s"]
            ),
            "$Time$&apos;.m4s"
        );
        assert_eq!(
            one(
                "./",
                "/z$$/$Bandwidth$/$Number$-$Time$",
                &["http://h.test/z$/200/3-600"]
            ),
            "../z$$/$Bandwidth$/$Number$-$Time$"
        );
        // La requête varie : le nom local de chaque segment en dépend, il reste distant. Seul :
        // c'est sa base qui devient distante. Avec une init copiée : son texte, `$` doublé.
        let set = |base: &str, media: &str| {
            let set = format!(
                "<BaseURL>{base}</BaseURL><SegmentTemplate initialization=\"i.mp4\" media=\"{media}\"/>"
            );
            mpd_with("", "", &set, "", "")
        };
        let run = |url: &str| {
            let r = rewrite_mpd(&set("/p$q/", "s.m4s?n=$Number$"), at, Some(&[url])).unwrap();
            assert_eq!(r.refused, Vec::new());
            r.text.unwrap()
        };
        assert_eq!(
            run("http://h.test/p$q/s.m4s?n=1"),
            set("http://h.test/p$q/", "http://h.test/p$$q/s.m4s?n=$Number$")
        );
        assert_eq!(
            run("http://h.test/p$q/i.mp4"),
            set("../p$q/", "http://h.test/p$$q/s.m4s?n=$Number$")
        );
    }

    /// Une valeur substituée ne finit jamais un encodage : `%$Number$E` donnerait « . ».
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn number_completing_an_escape_refused() {
        let media = "%$Number$E%$Number$E/%$Number$E%$Number$E/%$Number$E%$Number$E/etc/passwd";
        let set = format!("<SegmentTemplate media=\"{media}\"/>");
        let text = mpd_with("", "", &set, "", "");
        let want = text.replace(media, REFUSED_URI);
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
        assert_eq!(r.text.as_deref(), Some(&*want));
        let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
        assert_eq!(c.text.as_deref(), Some(&*want));
    }

    /// Choix d'une Representation : l'autre reste distante, à travers son propre `BaseURL` comme
    /// par une liste ; la copie ne désigne aucun fichier qu'elle n'a pas (Ruling 29).
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn unplanned_representations_stay_remote() {
        let list =
            "<SegmentList><SegmentURL media=\"1.m4s\"/><SegmentURL media=\"2.m4s\"/></SegmentList>";
        let at = "http://h.test/a/m.mpd";
        let text = mpd_with(
            "",
            "",
            list,
            "<BaseURL>v0/</BaseURL>",
            "<BaseURL>v1/</BaseURL><BaseURL>secours/</BaseURL>",
        );
        let urls = ["http://h.test/a/v0/1.m4s", "http://h.test/a/v0/2.m4s"];
        let r = rewrite_mpd(&text, at, Some(&urls)).unwrap();
        let out = r.text.unwrap();
        assert_eq!(
            out,
            text.replace(">v1/<", ">http://h.test/a/v1/<")
                .replace(">secours/<", ">http://h.test/a/secours/<")
        );
        let c = confine_mpd(
            &out,
            "h.test/a/m.mpd",
            &["h.test/a/v0/1.m4s", "h.test/a/v0/2.m4s"],
            &[],
        );
        assert!(c.text.is_none());
        // Fichier unique par Representation (`SegmentBase`).
        let text = mpd_with(
            "",
            "",
            "",
            "<BaseURL>v0.mp4</BaseURL><SegmentBase/>",
            "<BaseURL>v1.mp4</BaseURL><SegmentBase/>",
        );
        let r = rewrite_mpd(&text, at, Some(&["http://h.test/a/v0.mp4"])).unwrap();
        assert_eq!(
            r.text.unwrap(),
            text.replace("v1.mp4", "http://h.test/a/v1.mp4")
        );
        // Liste à URI propres : chaque segment absent du plan devient absolu.
        let text = mpd_with("", "", "", list, "");
        let r = rewrite_mpd(&text, at, Some(&["http://h.test/a/1.m4s"])).unwrap();
        assert_eq!(
            r.text.unwrap(),
            text.replace("\"2.m4s", "\"http://h.test/a/2.m4s")
        );
    }

    /// Un modèle qui désignerait un emplacement inutilisable (lien planté) est refusé.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn template_over_an_unusable_place_refused() {
        let text = mpd_with("", "", NUMBERED, "", "");
        let rels = ["h.test/a/v0/init.mp4", "h.test/a/v0/1.m4s"];
        assert!(
            confine_mpd(&text, "h.test/a/m.mpd", &rels, &[])
                .text
                .is_none()
        );
        let c = confine_mpd(&text, "h.test/a/m.mpd", &rels, &["h.test/a/v0/2.m4s"]);
        assert_eq!(
            c.text.unwrap(),
            text.replace("$RepresentationID$/$Number$.m4s", REFUSED_URI)
        );
    }

    /// Le nom d'un segment est retrouvé quels que soient les chiffres écrits dans le modèle.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn literal_digits_never_hide_a_name() {
        for (media, name) in [
            ("s1$Number$.m4s", "s17.m4s"),
            ("s$Number$1.m4s", "s71.m4s"),
            ("1111111111111111111/$Number$", "1111111111111111111/7"),
            ("$Number$/1111111111111111111", "7/1111111111111111111"),
            ("2222222222222222222-$Time$", "2222222222222222222-90"),
            (
                "$Time$2222222222222222222$Number%02d$",
                "90222222222222222222207",
            ),
            ("$Number$$Time$", "790"),
            ("s0$Number$.m4s", "s07.m4s"),
            ("$Number%020d$.m4s", "18000000000000000000.m4s"),
            ("$Time$-$Number%032d$", "5-00000000000018000000000000000000"),
            ("$Number$/$Time$/$Number$", "7/90/7"),
            ("$Time$/$Number%05d$.é", "90/00007.é"),
        ] {
            let set = format!("<SegmentTemplate media=\"{media}\"/>");
            let text = mpd_with("", "", &set, "", "");
            let rel = format!("h.test/a/{name}");
            let c = |rels: &[&str], barred: &[&str]| {
                confine_mpd(&text, "h.test/a/m.mpd", rels, barred).text
            };
            assert_eq!(c(&[&rel], &[]), None, "{media}");
            assert!(c(&["h.test/a/x"], &[]).is_some(), "{media}");
            assert!(
                c(&[&rel], &[&rel]).is_some(),
                "{media} : emplacement inutilisable"
            );
        }
    }

    /// Sur tout le corpus DASH, adresses telles quelles puis déplacées chez un autre hôte : le MPD
    /// réécrit, relu depuis sa place par le modèle, désigne exactement les fichiers du plan ; le
    /// contrôle final n'a rien à refuser, et aucune ligne ne bouge.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn corpus_copies_designate_the_planned_files() {
        let at = u("http://h.test/a/b/manifest.mpd");
        let rel = "h.test/a/b/manifest.mpd";
        let local = Url::from_file_path(Path::new(ROOT).join(rel)).unwrap();
        let mut rewritten = 0;
        for e in ma_testkit::all().iter().filter(|e| e.dash().is_some()) {
            let text = std::fs::read_to_string(ma_testkit::corpus_file(&e.name)).unwrap();
            let i = text.find("<Period").unwrap();
            let moved = |b: &str| format!("{}<BaseURL>{b}</BaseURL>{}", &text[..i], &text[i..]);
            for text in [
                text.clone(),
                moved("http://cdn.test/x/"),
                moved("/c%20d/"),
                moved("../"),
                moved("//cdn.test:8080/q.mpd?tok=1"),
                text.replace("media=\"", "media=\"http://cdn.test/m/")
                    .replace("initialization=\"", "initialization=\"/i/"),
            ] {
                let want = designated(&text, &at);
                assert_ne!(want, Vec::new());
                let urls: Vec<&str> = want.iter().map(Url::as_str).collect();
                let r = rewrite_mpd(&text, at.as_str(), Some(&urls)).unwrap();
                assert!(r.refused.is_empty(), "{} : {:?}", e.name, r.refused);
                rewritten += usize::from(r.text.is_some());
                let out = r.text.unwrap_or_else(|| text.clone());
                assert_eq!(out.lines().count(), text.lines().count());
                let paths = |v: Vec<Url>| -> Vec<PathBuf> {
                    v.iter()
                        .map(|x| {
                            x.to_file_path()
                                .unwrap_or_else(|()| panic!("{} : {x}\n{out}", e.name))
                        })
                        .collect()
                };
                let rels: Vec<PathBuf> = want.iter().map(|x| safe_rel(x).unwrap()).collect();
                assert_eq!(
                    paths(designated(&out, &local)),
                    rels.iter()
                        .map(|r| Path::new(ROOT).join(r))
                        .collect::<Vec<_>>(),
                    "{}\n{out}",
                    e.name
                );
                let rels: Vec<&str> = rels.iter().map(|r| r.to_str().unwrap()).collect();
                let c = confine_mpd(&out, rel, &rels, &[]);
                assert!(c.text.is_none(), "{} : {:?}", e.name, c.refused);
                assert_naive_inside(&out, rel, &e.name);
            }
        }
        assert!(rewritten >= 40, "{rewritten}");
    }

    /// Valeurs d'URI d'un serveur hostile.
    const HOSTILE: &[&str] = &[
        "../../../../etc/passwd",
        "..%2F..%2F..%2F..%2Fetc%2Fpasswd",
        "%2e%2e/%2E%2E/.%2e/../etc/passwd",
        "..\\..\\..\\..\\etc\\passwd",
        "/etc/passwd",
        "//localhost/etc/passwd",
        "///etc/passwd",
        "\\\\localhost\\etc\\passwd",
        "file:///etc/passwd",
        "file:/etc/passwd",
        "file:../../../../etc/passwd",
        "FiLe:///etc/passwd",
        " file:///etc/passwd",
        "f&#9;ile:///etc/passwd",
        "&#102;ile:///etc/passwd",
        ".&#10;./.&#13;./.&#9;./../etc/passwd",
        "http:../../../../etc/passwd",
        "http://h.test/../../../../etc/passwd",
        "http://h.test/a/%2e%2e/%2e%2e/%2e%2e/etc/passwd",
        "http://h.test/a/..%2f..%2f..%2f..%2fetc%2fpasswd",
        "x/../../../../../etc/passwd",
        "x$Number$/../../../../../etc/passwd",
        "%$Number$E%$Number$E/%$Number$E%$Number$E/%$Number$E%$Number$E/%$Number$E%$Number$E/etc/passwd",
        "$RepresentationID$/../../../../../etc/passwd",
        "$$/../../../../../etc/passwd",
        "$RepresentationID",
        "&inconnue;/../../../../etc/passwd",
        "media-analyzer-refused:",
        "../",
        "./",
        "?x",
        "#x",
        "i.mp4",
        "http://[",
        "data:text/plain,x",
        "\u{202e}../../../../etc/passwd",
    ];

    /// Attaque : valeurs hostiles à chaque place d'URI, `BaseURL` comprises. Après réécriture et
    /// contrôle final, ou après le contrôle seul, aucune ressource lue par le **modèle** ne sort
    /// de la destination, et rien n'y désigne un fichier hors du plan.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn hostile_values_never_leave_the_destination() {
        let rel = "h.test/a/m.mpd";
        let local = Url::from_file_path(Path::new(ROOT).join(rel)).unwrap();
        let plan = [
            "h.test/a/i.mp4",
            "h.test/a/v0/1.m4s",
            "h.test/a/v0/init.mp4",
        ];
        let urls: Vec<String> = plan.iter().map(|r| format!("http://{r}")).collect();
        let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
        let check = |text: &str, from: &str| {
            let c = confine_mpd(text, rel, &plan, &[]);
            let out = c.text.unwrap_or_else(|| text.to_owned());
            for d in designated(&out, &local) {
                if d.scheme() != "file" {
                    continue;
                }
                let p = d.to_file_path().unwrap_or_else(|()| panic!("{d} : {from}"));
                let inside = p
                    .strip_prefix(ROOT)
                    .unwrap_or_else(|_| panic!("{d} : {from}\n{out}"));
                assert!(
                    inside
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                        && inside.starts_with("h.test"),
                    "{d} : {from}\n{out}"
                );
            }
            assert_naive_inside(&out, rel, from);
            // Le contrôle est stable : un second passage n'a plus rien à refuser.
            assert!(
                confine_mpd(&out, rel, &plan, &[]).text.is_none(),
                "{from}\n{out}"
            );
        };
        let base = |v: &str| format!("<BaseURL>{v}</BaseURL>");
        let mut n = 0;
        for a in HOSTILE {
            for b in HOSTILE {
                let set = format!(
                    "<SegmentTemplate duration=\"2\" media=\"{b}\" initialization=\"{b}\"/>"
                );
                let v1 = format!(
                    "{}<SegmentList><Initialization sourceURL='{b}'/><SegmentURL media='{b}'/><SegmentURL/></SegmentList>",
                    base("sous/")
                );
                for text in [
                    mpd_with(&base(a), "", &set, "", &v1),
                    mpd_with(
                        &base(a),
                        &base(b),
                        &format!("<BaseURL>x/</BaseURL>{NUMBERED}"),
                        "",
                        &v1,
                    ),
                    mpd_with(
                        "",
                        "",
                        &set,
                        &base(a),
                        &format!("{}<SegmentBase/>", base(b)),
                    ),
                ] {
                    n += 1;
                    check(&text, &format!("{a} | {b}"));
                    for planned in [None, Some(&urls[..])] {
                        if planned.is_none() && a != b {
                            continue;
                        }
                        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", planned).unwrap();
                        let out = r.text.unwrap_or_else(|| text.clone());
                        // Une ressource distante ne devient jamais un fichier.
                        assert!(
                            designated(&out, &u("http://h.test/a/m.mpd"))
                                .iter()
                                .all(|d| d.scheme() != "file"),
                            "{a} | {b}\n{out}"
                        );
                        check(&out, &format!("réécrit : {a} | {b}"));
                    }
                }
            }
        }
        assert!(n > 3_000);
    }

    /// Bornes et annulation d'un MPD : taille réécrite, XML refusé, jeton levé.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn mpd_rewrite_bounded_and_cancellable() {
        let at = u("http://h.test/a/m.mpd");
        let text = mpd_with("<BaseURL>/x/</BaseURL>", "", NUMBERED, "", "");
        let run = |text: &str, room: u64, cancel: bool| {
            let mut room = room;
            rewrite_at(
                ManifestKind::Dash,
                text,
                &at,
                &at,
                None,
                &mut room,
                &AtomicBool::new(cancel),
            )
            .map(|r| r.text)
        };
        assert!(run(&text, u64::MAX, false).unwrap().is_some());
        assert!(matches!(
            run(&text, text.len() as u64 - 1, false),
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::Rewrite,
                ..
            })
        ));
        assert!(matches!(
            run(&text, u64::MAX, true),
            Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled
        ));
        for bad in [&text[..text.len() - 3], "<!DOCTYPE MPD><MPD/>", "#EXTM3U\n"] {
            assert!(
                matches!(
                    run(bad, u64::MAX, false),
                    Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Protocol
                ),
                "{bad}"
            );
        }
    }

    /// MPD au budget réel (P17) : 200 000 `SegmentURL` à URI absolues sur une ligne, puis la même
    /// liste héritée par 5 Representations à `BaseURL` propre (un million de places), puis des
    /// modèles hostiles.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    #[ignore = "lent : 200 000 SegmentURL, un million de places ; à lancer avant une fusion qui touche copy.rs"]
    #[allow(clippy::too_many_lines)] // trois charges, mesurées à la suite
    fn mpd_budget_real_constants() {
        use std::fmt::Write as _;

        let n = usize::try_from(ma_dash::MAX_SEGMENTS_PER_REPRESENTATION).unwrap();
        let mut list = String::from("<SegmentList>");
        let mut urls = Vec::with_capacity(n);
        for k in 0..n {
            write!(list, "<SegmentURL media=\"http://cdn.test/s/{k}.m4s\"/>").unwrap();
            urls.push(format!("http://cdn.test/s/{k}.m4s"));
        }
        list.push_str("</SegmentList>");
        let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
        let text = mpd_with("", "", "", &list, "").replace('\n', " ");
        let rels: Vec<&str> = urls.iter().map(|s| &s["http://".len()..]).collect();
        ma_testkit::reset_vm_hwm();
        let before = ma_testkit::vm_hwm();
        let t0 = std::time::Instant::now();
        let out = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&urls))
            .unwrap()
            .text
            .unwrap();
        assert_eq!(out.matches("\"../../cdn.test/s/").count(), n);
        assert!(
            confine_mpd(&out, "h.test/a/m.mpd", &rels, &[])
                .text
                .is_none()
        );
        let (time, grown) = (t0.elapsed(), ma_testkit::vm_hwm().saturating_sub(before));
        println!(
            "{n} SegmentURL, MPD de {} octets : {time:?}, {grown} octets",
            text.len()
        );
        assert!(time < Duration::from_secs(60), "{time:?}");
        assert!(grown < 512 << 20, "{grown}");

        // Liste courte à écrire, héritée 5 fois : un million de places, réécrites une fois chacune.
        let (mut list, mut five) = (String::new(), String::new());
        for k in 0..n - 1 {
            write!(list, "<SegmentURL media=\"{k}\"/>").unwrap();
        }
        for r in 0..5 {
            write!(
                five,
                "<Representation id=\"r{r}\"><BaseURL>r{r}/</BaseURL></Representation>"
            )
            .unwrap();
        }
        let text = mpd_with(
            "",
            "",
            &format!("<SegmentList>{list}</SegmentList>"),
            "",
            "",
        )
        .replace(
            "<Representation id=\"v0\" bandwidth=\"100\"></Representation>",
            "",
        )
        .replace(
            "<Representation id=\"v1\" bandwidth=\"200\"></Representation>",
            &five,
        );
        let t0 = std::time::Instant::now();
        let r = rewrite_mpd(
            &text,
            "http://h.test/a/m.mpd",
            Some(&["http://h.test/a/r3/7"]),
        )
        .unwrap();
        let out = r.text.unwrap();
        println!(
            "un million de places : {:?}, pic {} octets",
            t0.elapsed(),
            ma_testkit::vm_hwm()
        );
        assert_eq!(out.matches(">http://h.test/a/r").count(), 4);
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "{:?}",
            t0.elapsed()
        );

        // Attaque : modèles essayés contre tous les noms du plan sans jamais en donner un, à URL
        // courtes puis de près de 4 Kio. Le travail est borné : refus dit, pas de recherche sans
        // fin.
        for dots in [0, 1_900] {
            let media = format!("{}$Number%09d$.m4s", "./".repeat(dots));
            let set = format!("<SegmentTemplate media=\"{media}\"/>");
            let many = format!("<AdaptationSet>{set}<Representation id=\"x\"/></AdaptationSet>");
            let text = mpd_with("", &many.repeat(50), "", "", "");
            let t0 = std::time::Instant::now();
            let r = rewrite_mpd(&text, "http://cdn.test/s/m.mpd", Some(&urls));
            println!(
                "modèles hostiles de {} octets : {:?}",
                media.len(),
                t0.elapsed()
            );
            assert!(matches!(
                r,
                Err(CopyError::ManifestBudget {
                    cause: BudgetCause::Rewrite,
                    ..
                })
            ));
            assert!(
                t0.elapsed() < Duration::from_secs(300),
                "{:?}",
                t0.elapsed()
            );
        }
    }

    // --- Tour 1 : confinement pour tout lecteur ---

    /// Lecteur de MPD volontairement naïf, sans rien de `ma_dash` : balises et attributs lus sans
    /// espace de noms ni casse, substitution sur tout le chemin, « .. » réduits sur le texte.
    mod naive {
        use std::collections::BTreeSet;

        #[derive(Default, Debug)]
        pub struct Node {
            pub name: String,
            pub attrs: Vec<(String, String)>,
            /// Textes possibles : entier, et chaque morceau que séparent commentaires et CDATA.
            pub texts: Vec<String>,
            pub children: Vec<Node>,
        }

        fn unescape(s: &str) -> String {
            let mut out = String::new();
            let mut rest = s;
            while let Some(i) = rest.find('&') {
                out.push_str(&rest[..i]);
                let tail = &rest[i + 1..];
                let Some(e) = tail.find(';') else {
                    out.push('&');
                    rest = tail;
                    continue;
                };
                let name = &tail[..e];
                let code = name
                    .strip_prefix('#')
                    .and_then(|n| match n.strip_prefix('x') {
                        Some(h) => u32::from_str_radix(h, 16).ok(),
                        None => n.parse().ok(),
                    });
                match name {
                    "amp" => out.push('&'),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "quot" => out.push('"'),
                    "apos" => out.push('\''),
                    _ => out.extend(code.and_then(char::from_u32)),
                }
                rest = &tail[e + 1..];
            }
            out + rest
        }

        fn local(name: &str) -> String {
            name.rsplit(':').next().unwrap().to_ascii_lowercase()
        }

        /// Balise ouvrante lue après son chevron : élément, vide ou non, et la suite du texte.
        fn tag(text: &str) -> (Node, bool, &str) {
            let name = text
                .find(|c: char| c.is_whitespace() || "/>".contains(c))
                .unwrap_or(text.len());
            let mut n = Node {
                name: local(&text[..name]),
                ..Node::default()
            };
            let mut t = text[name..].trim_start();
            while !t.is_empty() && !t.starts_with(['/', '>']) {
                let Some((key, v)) = t.split_once('=') else {
                    break;
                };
                let v = v.trim_start();
                let Some(quote) = v.chars().next() else { break };
                let Some(end) = v[1..].find(quote) else { break };
                n.attrs.push((local(key.trim()), unescape(&v[1..=end])));
                t = v[end + 2..].trim_start();
            }
            let rest = t.split_once('>').map_or("", |(_, r)| r);
            (n, t.starts_with('/'), rest)
        }

        pub fn read(text: &str) -> Node {
            let mut stack = vec![Node::default()];
            let mut parts: Vec<Vec<String>> = vec![Vec::new()];
            let mut rest = text;
            let close = |stack: &mut Vec<Node>, parts: &mut Vec<Vec<String>>| {
                if stack.len() > 1 {
                    let mut n = stack.pop().unwrap();
                    let p = parts.pop().unwrap();
                    n.texts = p.clone();
                    n.texts.push(p.concat());
                    stack.last_mut().unwrap().children.push(n);
                }
            };
            while let Some(i) = rest.find('<') {
                parts.last_mut().unwrap().push(unescape(&rest[..i]));
                let tail = &rest[i..];
                let skip = |end: &str| tail.find(end).map_or(tail.len(), |e| e + end.len());
                if tail.starts_with("<!--") {
                    rest = &tail[skip("-->")..];
                } else if let Some(c) = tail.strip_prefix("<![CDATA[") {
                    let e = c.find("]]>").unwrap_or(c.len());
                    parts.last_mut().unwrap().push(c[..e].to_owned());
                    rest = &tail[skip("]]>")..];
                } else if tail.starts_with("<?") {
                    rest = &tail[skip("?>")..];
                } else if tail.starts_with("</") {
                    close(&mut stack, &mut parts);
                    rest = &tail[skip(">")..];
                } else {
                    let (n, empty, end) = tag(&tail[1..]);
                    rest = end;
                    stack.push(n);
                    parts.push(Vec::new());
                    if empty {
                        close(&mut stack, &mut parts);
                    }
                }
            }
            while stack.len() > 1 {
                close(&mut stack, &mut parts);
            }
            stack.pop().unwrap()
        }

        fn replace(s: &str, what: &str, by: &str) -> String {
            let mut out = String::new();
            let mut rest = s;
            while let Some(i) = rest.to_ascii_lowercase().find(what) {
                out.push_str(&rest[..i]);
                out.push_str(by);
                rest = &rest[i + what.len()..];
            }
            out + rest
        }

        fn remote(s: &str) -> bool {
            s.starts_with("http://") || s.starts_with("https://")
        }

        /// `v` sous `base`, à la façon d'un collage de textes.
        fn join(base: &str, v: &str) -> String {
            if remote(v) || v.starts_with('/') || v.to_ascii_lowercase().starts_with("file:") {
                return v.to_owned();
            }
            format!("{}{v}", &base[..=base.rfind('/').unwrap_or(0)])
        }

        /// Chemin ouvert : `None`, distant. « .. » réduits sur le texte.
        pub fn path(s: &str) -> Option<String> {
            if remote(s) {
                return None;
            }
            let s = s
                .to_ascii_lowercase()
                .find("file:")
                .filter(|i| *i == 0)
                .map_or(s, |_| &s[5..]);
            let mut out: Vec<&str> = Vec::new();
            for p in s.split('/') {
                match p {
                    "" | "." => {}
                    ".." => {
                        out.pop();
                    }
                    p => out.push(p),
                }
            }
            Some(format!("/{}", out.join("/")))
        }

        /// Tout ce qu'un tel lecteur pourrait ouvrir du MPD `text` lu en `at` : à chaque niveau,
        /// aucune, ou l'une des `BaseURL` ; chaque valeur seule, et après substitution.
        pub fn opened(text: &str, at: &str) -> BTreeSet<String> {
            let mut out = BTreeSet::new();
            walk(&read(text), &BTreeSet::from([at.to_owned()]), &[], &mut out);
            out
        }

        const LEVELS: [&str; 4] = ["mpd", "period", "adaptationset", "representation"];

        fn values(n: &Node, out: &mut Vec<String>) {
            for (k, v) in &n.attrs {
                if [
                    "media",
                    "initialization",
                    "index",
                    "sourceurl",
                    "bitstreamswitching",
                ]
                .contains(&k.as_str())
                {
                    out.push(v.clone());
                }
            }
            for c in &n.children {
                if !LEVELS.contains(&c.name.as_str()) {
                    values(c, out);
                }
            }
        }

        fn walk(n: &Node, bases: &BTreeSet<String>, up: &[String], out: &mut BTreeSet<String>) {
            let mut here = bases.clone();
            for c in n.children.iter().filter(|c| c.name == "baseurl") {
                for t in &c.texts {
                    here.extend(bases.iter().map(|b| join(b, t)));
                    here.extend(bases.iter().map(|b| join(b, t.trim())));
                }
            }
            let mut leaves = up.to_vec();
            for c in &n.children {
                if !LEVELS.contains(&c.name.as_str()) {
                    values(c, &mut leaves);
                }
            }
            let below: Vec<&Node> = n.children.iter().collect();
            for c in below {
                walk(c, &here, &leaves, out);
            }
            let all = |k: &str| -> Vec<&str> {
                let v = n.attrs.iter().filter(|(a, _)| a == k);
                v.map(|(_, v)| v.as_str()).collect()
            };
            if n.name == "representation" {
                for b in &here {
                    for v in leaves.iter().map(String::as_str).chain([""]) {
                        let s = if v.is_empty() { b.clone() } else { join(b, v) };
                        for id in all("id").into_iter().chain([""]) {
                            for bw in all("bandwidth").into_iter().chain(["1"]) {
                                let mut s = replace(&s, "$representationid$", id);
                                s = replace(&s, "$bandwidth$", bw);
                                s = replace(&s, "$number$", "7");
                                s = replace(&s, "$time$", "9");
                                out.extend(path(&s.replace("$$", "$")));
                            }
                        }
                    }
                }
            }
            for (k, v) in &n.attrs {
                if v.to_ascii_lowercase().trim().starts_with("file:") && k != "id" {
                    out.extend(path(v.trim()));
                }
            }
        }
    }

    /// Premier chemin hors de la destination qu'ouvrirait le lecteur naïf du MPD `text`, rangé en
    /// `rel`.
    fn naive_escape(text: &str, rel: &str) -> Option<String> {
        naive::opened(text, &format!("{ROOT}/{rel}"))
            .into_iter()
            .find(|p| p != ROOT && !p.starts_with(&format!("{ROOT}/")))
    }

    fn assert_naive_inside(text: &str, rel: &str, from: &str) {
        assert_eq!(naive_escape(text, rel), None, "{from}\n{text}");
    }

    /// Le lecteur naïf suit bien les deux formes de la relecture : l'oracle voit la sortie.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn naive_reader_follows_the_hostile_forms() {
        let at = "/d/h.test/a/m.mpd";
        for (base, id, media) in [
            (
                "<x:BaseURL xmlns:x=\"urn:x\">../../../secret.mp4</x:BaseURL>",
                "v0",
                "",
            ),
            (
                "<BaseURL>$RepresentationID$/</BaseURL>",
                "../../..",
                "secret.mp4",
            ),
        ] {
            let list = format!("<SegmentList><SegmentURL media=\"{media}\"/></SegmentList>");
            let text = mpd_with("", "", "", &format!("{base}{list}"), "")
                .replace("id=\"v0\"", &format!("id=\"{id}\""));
            assert!(naive::opened(&text, at).contains("/secret.mp4"), "{base}");
        }
    }

    /// Lectures divergentes d'un même MPD : la copie n'en laisse aucune sortir de la destination.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    #[allow(clippy::too_many_lines)] // une ligne par forme
    fn divergent_readings_stay_inside() {
        let list = |m: &str| format!("<SegmentList><SegmentURL media=\"{m}\"/></SegmentList>");
        let up = "../../../../secret.mp4";
        let cases = [
            // Espace de noms étranger, préfixe, casse.
            (
                "base étrangère",
                format!(
                    "<x:BaseURL xmlns:x=\"urn:x\">{up}</x:BaseURL>{}",
                    list("i.mp4")
                ),
            ),
            (
                "base sans espace",
                format!("<BaseURL xmlns=\"\">{up}</BaseURL>{}", list("i.mp4")),
            ),
            (
                "casse de l'élément",
                format!("<baseurl>{up}</baseurl>{}", list("i.mp4")),
            ),
            (
                "casse de la liste",
                format!("<segmentlist><SEGMENTURL media=\"{up}\"/></segmentlist>"),
            ),
            (
                "casse de l'attribut",
                format!("<SegmentList><SegmentURL Media=\"{up}\"/></SegmentList>"),
            ),
            (
                "attribut préfixé",
                format!(
                    "<SegmentList><SegmentURL xmlns:x=\"urn:x\" media=\"i.mp4\" x:media=\"{up}\"/></SegmentList>"
                ),
            ),
            (
                "liste étrangère",
                format!(
                    "<x:SegmentList xmlns:x=\"urn:x\"><x:SegmentURL media=\"{up}\"/></x:SegmentList>"
                ),
            ),
            // Identifiants hors d'un modèle, et substitution sur tout le chemin.
            (
                "identifiant dans une base",
                format!(
                    "<BaseURL>$RepresentationID$/</BaseURL>{}",
                    list("secret.mp4")
                ),
            ),
            (
                "casse de l'identifiant",
                format!(
                    "<BaseURL>$representationid$/</BaseURL>{}",
                    list("secret.mp4")
                ),
            ),
            (
                "identifiant dans une liste",
                list("$RepresentationID$/secret.mp4"),
            ),
            (
                "débit dans une base",
                format!("<BaseURL>$Bandwidth$/</BaseURL>{}", list("secret.mp4")),
            ),
            (
                "débit dans un modèle",
                "<SegmentTemplate media=\"$Bandwidth$/secret.mp4\"/>".to_owned(),
            ),
            (
                "$$ autour de l'identifiant",
                "<SegmentTemplate media=\"$$RepresentationID$$/secret.mp4\"/>".to_owned(),
            ),
            // Texte découpé, base qu'un autre lecteur ne voit pas.
            (
                "base en CDATA",
                format!(
                    "<BaseURL><![CDATA[v/w/x/y/]]></BaseURL>{}",
                    list("../../../../i.mp4")
                ),
            ),
            (
                "base découpée",
                format!(
                    "<BaseURL>v/w/x/y/<!-- -->../../../../</BaseURL>{}",
                    list("i.mp4")
                ),
            ),
            (
                "base préfixée",
                format!(
                    "<d:BaseURL xmlns:d=\"urn:mpeg:dash:schema:mpd:2011\">v/w/x/y/</d:BaseURL>{}",
                    list("../../../../i.mp4")
                ),
            ),
            (
                "base distante",
                format!(
                    "<BaseURL><![CDATA[http://h.test/a/v/w/x/y/]]></BaseURL>{}",
                    list(up)
                ),
            ),
            // Barres et segments qu'un lecteur de chemins ne compte pas comme une URL.
            ("barres inverses", list("a\\b\\c\\d/../../../../i.mp4")),
            ("segments vides", list("a////../../../../i.mp4")),
            ("requête", list("i.mp4?/../../../../../secret.mp4")),
            ("fragment", list("i.mp4#/../../../../../secret.mp4")),
            (
                "adresse en majuscules",
                list("HTTP://h.test/a/x/../../../../../../../secret.mp4"),
            ),
            (
                "adresse à blancs",
                format!(
                    "<BaseURL>\n http://h.test/x/../../../../../../../../secret.mp4</BaseURL>{}",
                    list("")
                ),
            ),
            // Rechange, place inhabituelle, base de XML.
            (
                "bases de rechange",
                format!("<BaseURL>./</BaseURL><BaseURL>{up}</BaseURL><BaseURL>v/w/</BaseURL>"),
            ),
            (
                "base mal placée",
                format!(
                    "<SegmentList><BaseURL>{up}</BaseURL><SegmentURL media=\"i.mp4\"/></SegmentList>"
                ),
            ),
            ("protocole imbriqué", list("crypto:file:///etc/passwd")),
        ];
        let rel = "h.test/a/m.mpd";
        let rels = [
            "h.test/a/i.mp4",
            "h.test/a/secret.mp4",
            "h.test/a/$RepresentationID$/secret.mp4",
            "h.test/a/$representationid$/secret.mp4",
            "h.test/a/v/w/x/y/i.mp4",
            "h.test/a/0/secret.mp4",
            "h.test/a/v1/secret.mp4",
        ];
        let urls: Vec<String> = rels.iter().map(|r| format!("http://{r}")).collect();
        let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
        let mut escapes: Vec<String> = Vec::new();
        for (what, body) in &cases {
            for (id, bandwidth) in [
                ("v0", "100"),
                ("../../..", "../../.."),
                ("x/../../../../x", "1"),
            ] {
                let text = mpd_with("", "", "", body, "").replace(
                    "id=\"v0\" bandwidth=\"100\"",
                    &format!("id=\"{id}\" bandwidth=\"{bandwidth}\""),
                );
                let from = format!("{what}, {id}");
                let c = confine_mpd(&text, rel, &rels, &[]);
                escapes.extend(
                    naive_escape(&c.text.unwrap_or_else(|| text.clone()), rel)
                        .map(|p| format!("{from} : {p}")),
                );
                for planned in [None, Some(&urls[..])] {
                    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", planned).unwrap();
                    let out = r.text.unwrap_or_else(|| text.clone());
                    escapes
                        .extend(naive_escape(&out, rel).map(|p| format!("réécrit, {from} : {p}")));
                    let c = confine_mpd(&out, rel, &rels, &[]);
                    escapes.extend(
                        naive_escape(&c.text.unwrap_or(out), rel)
                            .map(|p| format!("les deux, {from} : {p}")),
                    );
                }
            }
        }
        assert_eq!(escapes, Vec::<String>::new());
    }

    /// Representation ou niveau d'un autre espace, dont hérite le modèle de l'`AdaptationSet` ; et
    /// identifiant dans le chemin du MPD lui-même.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn stray_representations_and_location() {
        let rel = "h.test/a/m.mpd";
        for stray in [
            "<x:Representation xmlns:x=\"urn:x\" id=\"../../..\"/>",
            "<representation ID=\"../../..\"/>",
            "<x:Group xmlns:x=\"urn:x\"><Representation id=\"../../..\"/></x:Group>",
            "<Representation xmlns:x=\"urn:x\" id=\"v2\" x:id=\"../../..\"/>",
        ] {
            let set = format!("<SegmentTemplate media=\"$RepresentationID$/s.mp4\"/>{stray}");
            let text = mpd_with("", "", &set, "", "");
            let c = confine_mpd(&text, rel, &["h.test/a/v0/s.mp4"], &[]);
            let want = text.replace("$RepresentationID$/s.mp4", REFUSED_URI);
            assert_eq!(c.text.as_deref(), Some(&*want), "{stray}");
            let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
            assert_eq!(r.text.as_deref(), Some(&*want), "{stray}");
        }
        // Chemin du MPD, ou de la destination, à identifiant : substitué sous toute URI, refusé.
        let text = mpd_with("", "", NUMBERED, "", "");
        let refused = |r: Result<Rewritten, CopyError>| matches!(r, Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Protocol);
        for dir in ["$RepresentationID$", "%24bandwidth%24", "x$Number$"] {
            let at = format!("http://h.test/{dir}/m.mpd");
            assert!(refused(rewrite_mpd(&text, &at, None)), "{dir}");
        }
        assert!(!refused(rewrite_mpd(
            &text,
            "http://h.test/$time/m.mpd",
            None
        )));
        let rel = "h.test/$RepresentationID$/m.mpd";
        assert!(refused(try_confine_mpd(&text, rel, &[], &[])));
    }

    /// MPD ordinaire à extensions : copié tel quel ; leurs URL, quand il y en a, restent distantes.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn ordinary_extensions_are_kept() {
        let head = concat!(
            "<ProgramInformation moreInformationURL=\"http://h.test/info\"><Title>Essai : file 1</Title></ProgramInformation>",
            "<UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:direct:2014\" value=\"2026-01-01T00:00:00Z\"/>",
        );
        let period = concat!(
            "<EventStream schemeIdUri=\"urn:scte:scte35:2014:xml+bin\" timescale=\"90000\"><Event presentationTime=\"0\">",
            "<scte35:Signal xmlns:scte35=\"http://www.scte.org/schemas/35/2016\"><scte35:Binary>/DAlAAAAAAAAAP/wFAUAAAAB</scte35:Binary></scte35:Signal>",
            "</Event></EventStream>",
        );
        let set = concat!(
            "<ContentProtection xmlns:cenc=\"urn:mpeg:cenc:2013\" schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\" value=\"cenc\" cenc:default_KID=\"00000000-0000-0000-0000-000000000000\">",
            "<cenc:pssh>AAAAMnBzc2gAAAAA</cenc:pssh></ContentProtection>",
            "<ContentProtection xmlns:mspr=\"urn:microsoft:playready\" schemeIdUri=\"urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95\"><mspr:pro>AAAA//8=</mspr:pro></ContentProtection>",
            "<ContentProtection xmlns:dashif=\"https://dashif.org/CPS\" schemeIdUri=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"><dashif:Laurl>https://lic.test/w</dashif:Laurl></ContentProtection>",
            "<SupplementalProperty schemeIdUri=\"urn:mpeg:mpegB:cicp:ColourPrimaries\" value=\"1\"/>",
            "<EssentialProperty schemeIdUri=\"http://dashif.org/guidelines/trickmode\" value=\"1/2\"/>",
        );
        let text = mpd_with(head, period, &format!("{set}{NUMBERED}"), "", "");
        let urls = ["http://h.test/a/v0/init.mp4", "http://h.test/a/v0/1.m4s"];
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&urls)).unwrap();
        assert_eq!((r.text, r.refused), (None, Vec::new()));
        let rels = ["h.test/a/v0/init.mp4", "h.test/a/v0/1.m4s"];
        assert!(
            confine_mpd(&text, "h.test/a/m.mpd", &rels, &[])
                .text
                .is_none()
        );
    }

    /// Autres URI du MPD : distantes ; toute valeur qui reste et se lit `file:` est refusée.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn other_uris_remote_and_file_refused() {
        let far = "http://h.test/a/n.mpd";
        for (xml, value, want) in [
            (
                "<ImportedMPD earliestResolutionTimeOffset=\"5\">n.mpd</ImportedMPD>",
                "n.mpd",
                far,
            ),
            (
                "<ContentSteering proxyServerURL=\"n.mpd\">http://h.test/s</ContentSteering>",
                "n.mpd",
                far,
            ),
            (
                "<ProgramInformation moreInformationURL=\"n.mpd\"/>",
                "n.mpd",
                far,
            ),
            (
                "<x:Certurl xmlns:x=\"urn:x\">n.mpd</x:Certurl>",
                "n.mpd",
                far,
            ),
            (
                "<SupplementalProperty schemeIdUri=\"urn:mpeg:dash:mpd-chaining:2016\" value=\"n.mpd\"/>",
                "n.mpd",
                far,
            ),
            (
                "<EssentialProperty schemeIdUri=\"urn:mpeg:dash:fallback:2016\" value=\"n.mpd\"/>",
                "n.mpd",
                far,
            ),
            (
                "<x:Foo xmlns:x=\"urn:x\" xml:base=\"n.mpd\"/>",
                "n.mpd",
                far,
            ),
            (
                "<x:Foo xmlns:x=\"urn:x\" y=\"file:///etc/passwd\"/>",
                "file:///etc/passwd",
                REFUSED_URI,
            ),
            (
                "<x:Foo xmlns:x=\"urn:x\">FI&#x4C;E:/etc/passwd</x:Foo>",
                "FI&#x4C;E:/etc/passwd",
                REFUSED_URI,
            ),
            (
                "<x:Foo xmlns:x=\"urn:x\"><x:B/><![CDATA[file:x]]><x:B/></x:Foo>",
                "<![CDATA[file:x]]>",
                REFUSED_URI,
            ),
            (
                "<SupplementalProperty schemeIdUri=\"u\" value=\"a file:///x\"/>",
                "a file:///x",
                REFUSED_URI,
            ),
            (
                "<Location>crypto:file:///etc/passwd</Location>",
                "crypto:file:///etc/passwd",
                REFUSED_URI,
            ),
            (
                "<Location>concat:/etc/passwd</Location>",
                "concat:/etc/passwd",
                REFUSED_URI,
            ),
            (
                "<EventStream><Event><x xmlns=\"urn:x\" u=\"file:/x\"/></Event></EventStream>",
                "file:/x",
                REFUSED_URI,
            ),
        ] {
            let text = mpd_with(xml, "", "", "", "");
            let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
            assert_eq!(
                r.text.as_deref(),
                Some(&*text.replace(value, want)),
                "{xml}"
            );
            assert_eq!(r.refused.len(), usize::from(want == REFUSED_URI), "{xml}");
            let c = confine_mpd(&text, "h.test/a/m.mpd", &[], &[]);
            assert_eq!(
                c.text.as_deref(),
                Some(&*text.replace(value, REFUSED_URI)),
                "{xml}"
            );
        }
    }

    /// Jeton levé **pendant** la réécriture, puis pendant le contrôle : rendu en moins de 500 ms.
    #[ma_trace::covers("NET.DL.03")]
    #[test]
    fn mpd_cancelled_midway() {
        let n = 60_000;
        let list = "<SegmentURL media=\"i.mp4\"/>".repeat(n);
        let text = mpd_with(
            "",
            "",
            "",
            &format!("<SegmentList>{list}</SegmentList>"),
            "",
        );
        let at = u("http://h.test/a/m.mpd");
        let extraction = {
            let t0 = std::time::Instant::now();
            spans(ManifestKind::Dash, &text, &AtomicBool::new(false), &at).unwrap();
            t0.elapsed()
        };
        let stopped = |run: &(dyn Fn(&AtomicBool, &mut u64) -> Result<(), CopyError> + Sync)| {
            let mut room = u64::MAX;
            let t0 = std::time::Instant::now();
            run(&AtomicBool::new(false), &mut room).unwrap();
            // À mi-chemin de ce qui suit l'extraction.
            let wait = extraction + t0.elapsed().saturating_sub(extraction) / 2;
            let cancel = AtomicBool::new(false);
            let (r, raised, end) = std::thread::scope(|s| {
                let h = s.spawn(|| {
                    std::thread::sleep(wait);
                    cancel.store(true, Ordering::SeqCst);
                    std::time::Instant::now()
                });
                let r = run(&cancel, &mut room);
                let end = std::time::Instant::now();
                (r, h.join().unwrap(), end)
            });
            assert!(
                matches!(r, Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled),
                "terminé avant l'annulation"
            );
            let late = end.saturating_duration_since(raised);
            assert!(late < Duration::from_millis(500), "{late:?}");
        };
        stopped(&|cancel, room| {
            rewrite_at(ManifestKind::Dash, &text, &at, &at, None, room, cancel).map(|_| ())
        });
        let root = Path::new(ROOT);
        let rels = ["h.test/a/m.mpd", "h.test/a/i.mp4"];
        let allowed = Allowed {
            root,
            rels: rels.iter().map(Path::new).collect(),
            names: names(&rels),
            unusable: names(&[]),
        };
        let local = root.join(rels[0]);
        stopped(&|cancel, room| {
            confine(
                ManifestKind::Dash,
                &text,
                &local,
                &allowed,
                room,
                cancel,
                &at,
            )
            .map(|_| ())
        });
    }
}
