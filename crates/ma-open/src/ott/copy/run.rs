//! Exécution d'un plan de copie ([`run_copy`]) : tout s'écrit dans un dossier tenu ouvert et
//! verrouillé ([`super::dir`]), sous les seuls noms du plan.
//!
//! Ordre : dossier et verrou ; originaux ; table `en-cours`, toutes ses lignes attendues ;
//! ressources, en parallèle ; manifestes réécrits, la racine en dernier ; table `finie`. Le manifeste à
//! ouvrir n'existe donc que si tout ce qu'il cite a été traité, et une copie arrêtée se reconnaît à sa
//! table. Arrêtée avant sa table, une copie neuve ne laisse rien ; après, sa table note les fichiers
//! étrangers vus à ses places ([`Shared::note_foreign`]).
//!
//! **Copie à compléter** : la table dit les noms ; le journal (module `journal`) dit quels fichiers
//! présents sont ceux de la copie. Un fichier qu'il ne prouve pas, à une place que la table ne dit pas
//! écrite, n'est ni remplacé ni supprimé. À une place `copie`, un fichier d'une autre taille que celle
//! notée est **abîmé** : reçu de nouveau et remplacé, preuve ou non ; gardé si la réception échoue. De
//! même un original, ou un manifeste réécrit que cite une table finie, dont le contenu a changé. Un
//! manifeste au même contenu n'est pas réécrit : reprendre ne touche pas aux originaux intacts, et n'en
//! ajoute que de nouveaux avant la table.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read as _, Write};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ma_io::NetErrorKind;
use ma_net::HttpClient;
use url::Url;

use super::dir::{CopyDir, DirError, Part, Placed};
use super::journal::{Journal, Refusal, Stamp};
use super::names::{CopyName, LocalName, Media};
use super::resume::{Watched, same_manifests};
use super::table::{Entry, Head, Read, Table, TableChoice, Why, read, write};
use super::{
    BudgetCause, CopyError, CopyItem, CopyOutcome, CopyPlan, CopyProgress, MAX_FOREIGN_LISTED,
    MAX_URI_BYTES, MissingList, MissingReason, Ticker, WATCH, cancelled, fnv1a, head_of,
    is_manifest, key, over, place, sweep_orphan_parts, web,
};
use crate::ott::MAX_SEGMENT_BYTES;
use crate::ott::dash::{DashClock, SystemClock};

/// Bloc du disque : unité de la place comptée par une copie.
pub const DISK_BLOCK: u64 = 4096;
/// Écart entre l'occupation et la permission du budget sous lequel une permission de plus est
/// demandée.
const GRANT_SLACK: u64 = 1 << 20;
/// `HEAD` en échec d'affilée après lesquels un serveur n'est plus interrogé sur les fichiers déjà
/// présents.
const MAX_HEAD_FAILURES: u32 = 3;

/// Où une copie s'écrit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyTarget {
    /// Dossier neuf de ce nom sous la destination, « -2 », « -3 »… s'il est pris.
    New(CopyName),
    /// Dossier d'une copie de la même adresse, aux mêmes manifestes et au choix compris dans celui du
    /// plan ([`super::resume::launch`]), à compléter : seuls les fichiers qu'elle a écrits peuvent y être
    /// remplacés.
    Existing(PathBuf),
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

    /// La copie s'écrit dans le dossier `path` (chemin complet), qui existe et qu'elle a verrouillé.
    fn folder(&self, path: &Path) {
        let _ = path;
    }

    /// Fichier `file` créé par la copie à `part`, encore vide : appelé avant toute écriture ; ou son
    /// fichier de verrou, qui peut avoir déjà un contenu, qu'elle compte alors.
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

/// Issue d'une ressource du plan.
enum Fetch {
    /// `len` octets reçus de l'adresse finale `last`, ou gardés d'une copie précédente.
    Done {
        len: u64,
        last: Url,
    },
    Missing(MissingReason),
    /// Fichier de la copie abîmé et pas reçu de nouveau, ou que le système refuse de lire : gardé, et sa
    /// ligne avec lui, pour que la relance suivante le juge.
    Damaged(MissingReason),
    /// Copie arrêtée : annulation, budget dépassé, ou erreur fatale (posée dans `fatal`).
    Stop,
}

/// Sort d'un fichier déjà présent ([`Shared::present`]).
enum Present {
    /// Gardé : même taille, ou taille que le serveur ne donne pas.
    Keep,
    /// Taille différente : à reprendre.
    Stale,
    Stop,
    /// Plus sur le serveur (404, 410).
    Gone,
}

/// Ce que le serveur annonce d'une ressource ([`Shared::told`]).
enum Told {
    /// Sa taille.
    Len(u64),
    /// Rien qui se compare : pas de taille, une taille nulle, ou pas de réponse.
    Nothing,
    /// Elle n'existe plus (404, 410).
    Gone,
    Stop,
}

/// Ce que dit la table d'une copie à compléter.
#[derive(Default)]
struct Old {
    /// Ressources reçues : taille, adresse demandée et finale.
    copied: HashMap<LocalName, (u64, Url, Url)>,
    /// Sous-dossiers de ses fichiers.
    folders: HashSet<String>,
    /// Manifestes qu'elle dit écrits : les originaux qu'elle cite, et ceux réécrits si elle est finie, sans
    /// fichier étranger à leur place.
    pages: HashSet<LocalName>,
    choice: Option<TableChoice>,
}

/// État partagé d'une copie.
struct Shared<'a> {
    client: &'a HttpClient,
    plan: &'a CopyPlan,
    dir: &'a CopyDir,
    old: HashMap<LocalName, (u64, Url, Url)>,
    /// [`Old::pages`].
    old_pages: HashSet<LocalName>,
    /// La copie a déjà ce choix : ses manifestes réécrits n'ont pas à changer.
    same_choice: bool,
    /// Manifestes abîmés, à remplacer.
    damaged: Mutex<HashSet<LocalName>>,
    journal: Journal,
    /// Dossier neuf : rien n'y est remplacé.
    fresh: bool,
    /// Sous-dossiers dont la place est comptée.
    folders: Mutex<HashSet<String>>,
    done: AtomicU32,
    /// Octets des fichiers faits ou en cours (progression ; fichiers sautés compris).
    bytes: AtomicU64,
    /// Place occupée par cette copie (budget) : corps écrits, un bloc par fichier en cours ou
    /// fait, un bloc par dossier créé.
    written: AtomicU64,
    budget: &'a dyn CopyBudget,
    /// Dernière permission du budget ([`CopyBudget::allow`]).
    allowed: AtomicU64,
    /// Tenu pendant une demande de permission (une à la fois).
    grow: Mutex<()>,
    /// Jeton des lectures : levé par l'annulation, un dépassement du budget ou une erreur fatale.
    halt: AtomicBool,
    over: AtomicBool,
    fatal: Mutex<Option<CopyError>>,
    /// [`CopyOutcome::replaced`], [`CopyOutcome::unverified`] et [`CopyOutcome::repaired`].
    replaced: AtomicU32,
    unverified: AtomicU32,
    repaired: AtomicU32,
    /// `HEAD` en échec d'affilée, par serveur ([`MAX_HEAD_FAILURES`]).
    head_failures: Mutex<HashMap<url::Origin, u32>>,
    cancel: &'a AtomicBool,
    progress: &'a (dyn Fn(CopyProgress) + Sync),
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn disk_full(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    )
}

impl From<DirError> for CopyError {
    fn from(e: DirError) -> CopyError {
        match e {
            DirError::Link { path, outside } => CopyError::Link { path, outside },
            DirError::Occupied { path, folder } => CopyError::Occupied { path, folder },
            DirError::Mount { path } => CopyError::Mount { path },
            DirError::Busy { path } => CopyError::Busy { path },
            DirError::Io(e) => CopyError::Io(e),
        }
    }
}

/// Ligne de la table pour une ressource absente.
pub(super) fn why(reason: &MissingReason) -> Why {
    match reason {
        MissingReason::Refused => Why::Net(NetErrorKind::Refused),
        MissingReason::TooLarge { .. } => Why::Net(NetErrorKind::TooLarge),
        MissingReason::NotMedia => Why::NotMedia,
        MissingReason::Unreadable | MissingReason::Unreachable(NetErrorKind::Cancelled) => {
            Why::Unreadable
        }
        MissingReason::Unreachable(kind) => Why::Net(kind.clone()),
        MissingReason::NameCollision
        | MissingReason::Uncopiable
        | MissingReason::Unwritable
        | MissingReason::Link { .. }
        | MissingReason::Mount { .. }
        | MissingReason::Occupied { .. } => Why::Place,
    }
}

/// Raison d'une ressource dont la place échoue par `e`.
fn misplaced(e: DirError) -> MissingReason {
    match e {
        DirError::Link { path, outside } => MissingReason::Link { path, outside },
        DirError::Occupied { path, .. } => MissingReason::Occupied { path },
        DirError::Mount { path } => MissingReason::Mount { path },
        DirError::Busy { .. } | DirError::Io(_) => MissingReason::Unwritable,
    }
}

/// Pourquoi le corps reçu dans `file` n'est pas gardé : un manifeste à la place d'un segment ou
/// d'un init, un corps illisible, donc impossible à juger, ou une page d'erreur servie à la place de
/// `old`, le fichier qu'il remplacerait ; `None` : gardé. `damaged` : nom de `old`, qui, abîmé, ne dit
/// plus toujours ce qu'il était ; intact, il peut être chiffré, et ne le dire jamais.
fn refused_body(
    file: &File,
    old: Option<&File>,
    damaged: Option<&LocalName>,
) -> Option<MissingReason> {
    let Ok(head) = head_of(file) else {
        return Some(MissingReason::Unwritable);
    };
    // Abîmé, sa tête peut être intacte.
    let worse = || {
        let before = old.and_then(|f| head_of(f).ok());
        damaged.is_some_and(|name| unexpected(name, &head))
            || before.as_ref().is_some_and(|old| degraded(old, &head))
            || (old.is_some() && error_page(&head) && !before.is_some_and(|old| error_page(&old)))
    };
    (is_manifest(&head) || worse()).then_some(MissingReason::NotMedia)
}

/// `new` n'est pas un média là où `old` en était un : type perdu ; ou, l'ancien n'étant pas reconnu
/// (chiffré), du texte à la place d'octets.
fn degraded(old: &[u8], new: &[u8]) -> bool {
    Media::of_head(new).is_none() && (Media::of_head(old).is_some() || (text(new) && !text(old)))
}

/// `head` commence une page HTML, quel que soit son encodage, ou du gzip : jamais un média.
fn error_page(head: &[u8]) -> bool {
    // UTF-16 : un octet sur deux est nul.
    let plain = head.iter().filter(|b| **b != 0);
    let plain: Vec<u8> = plain.map(u8::to_ascii_lowercase).collect();
    let has = |mark: &[u8]| plain.windows(mark.len()).any(|w| w == mark);
    has(b"<html") || has(b"<!doctype html") || head.starts_with(&[0x1f, 0x8b, 8])
}

/// `head`, tête du corps reçu pour `name`, n'est pas ce que son type demande : un corps vide, une page
/// d'erreur ([`error_page`]), ou du texte qui n'est pas celui d'un sous-titre. Des octets
/// non reconnus peuvent être chiffrés ; un sous-titre, commencer par un long commentaire.
fn unexpected(name: &LocalName, head: &[u8]) -> bool {
    if error_page(head) {
        return true;
    }
    let subtitle = match (Media::of_name(name), Media::of_head(head)) {
        (Some(want @ (Media::Vtt | Media::Ttml)), Some(got)) => got == want,
        (Some(Media::Vtt | Media::Ttml), None) => {
            let first = head.iter().find(|b| !b.is_ascii_whitespace());
            first.is_some_and(|b| !b"{[".contains(b))
        }
        // Type inconnu dès la copie.
        (None, got) => got.is_some(),
        _ => false,
    };
    text(head) && !subtitle
}

/// `b`, tête d'un fichier, est du texte ; vide, aussi.
fn text(b: &[u8]) -> bool {
    let control = |c: char| c.is_control() && !c.is_whitespace();
    // Une tête coupée au milieu d'un caractère reste du texte.
    let whole = match std::str::from_utf8(b) {
        Ok(s) => s,
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return false,
    };
    !whole.contains(control)
}

/// Le contenu de `file` est `bytes`.
fn same_bytes(file: &File, bytes: &[u8]) -> bool {
    if !file.metadata().is_ok_and(|m| m.len() == bytes.len() as u64) {
        return false;
    }
    let mut r = BufReader::with_capacity(64 << 10, file);
    let mut block = vec![0; 64 << 10];
    bytes.chunks(block.len()).all(|want| {
        let got = &mut block[..want.len()];
        r.read_exact(got).is_ok() && got == want
    })
}

/// `a` et `b` sont un même fichier, que rien n'a changé d'une ouverture à l'autre.
fn unchanged(a: &File, b: &File) -> bool {
    let of = |f: &File| {
        let m = f.metadata().ok()?;
        let (changed, modified) = ((m.ctime(), m.ctime_nsec()), (m.mtime(), m.mtime_nsec()));
        Some((m.dev(), m.ino(), m.len(), modified, changed))
    };
    of(a).is_some_and(|a| of(b) == Some(a))
}

/// Fichier partiel dont chaque octet est compté dans le budget avant d'être écrit.
struct Charged<'a> {
    file: &'a mut File,
    sh: &'a Shared<'a>,
    n: u64,
}

impl Write for Charged<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.n += buf.len() as u64;
        if !self.sh.charge(buf.len() as u64) {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        self.file.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl<'a> Shared<'a> {
    fn new(
        (client, dir, plan): (&'a HttpClient, &'a CopyDir, &'a CopyPlan),
        (old, journal): (Option<Old>, Journal),
        budget: &'a dyn CopyBudget,
        cancel: &'a AtomicBool,
        progress: &'a (dyn Fn(CopyProgress) + Sync),
    ) -> Shared<'a> {
        let fresh = old.is_none();
        let old = old.unwrap_or_default();
        Shared {
            client,
            plan,
            dir,
            // Dossiers déjà là : leur place n'est pas celle de cette exécution.
            folders: Mutex::new(old.folders),
            old: old.copied,
            old_pages: old.pages,
            same_choice: old.choice.as_ref() == Some(&plan.choice),
            damaged: Mutex::new(HashSet::new()),
            journal,
            fresh,
            done: AtomicU32::new(0),
            bytes: AtomicU64::new(0),
            written: AtomicU64::new(0),
            budget,
            allowed: AtomicU64::new(budget.allow(0, GRANT_SLACK)),
            grow: Mutex::new(()),
            halt: AtomicBool::new(false),
            over: AtomicBool::new(false),
            fatal: Mutex::new(None),
            replaced: AtomicU32::new(0),
            unverified: AtomicU32::new(0),
            repaired: AtomicU32::new(0),
            head_failures: Mutex::new(HashMap::new()),
            cancel,
            progress,
        }
    }

    fn report(&self) {
        (self.progress)(CopyProgress {
            files_done: self.done.load(Ordering::SeqCst),
            files_total: u32::try_from(self.plan.files()).unwrap_or(u32::MAX),
            bytes: self.bytes.load(Ordering::SeqCst),
            bytes_estimate: self.plan.estimate_bytes,
            occupied: self.written.load(Ordering::SeqCst),
        });
    }

    fn one_done(&self) {
        self.done.fetch_add(1, Ordering::SeqCst);
        self.report();
    }

    fn fatal(&self, e: CopyError) -> Fetch {
        self.halt.store(true, Ordering::SeqCst);
        locked(&self.fatal).get_or_insert(e);
        Fetch::Stop
    }

    fn no_space(&self) -> CopyError {
        CopyError::NoSpace {
            written: self.written.load(Ordering::SeqCst),
            limit: self.allowed.load(Ordering::SeqCst),
        }
    }

    /// Échec d'une écriture : le disque plein et le budget ont leur propre cause.
    fn failed(&self, e: impl Into<CopyError>) -> CopyError {
        match e.into() {
            CopyError::Io(e) if disk_full(&e) => self.no_space(),
            e => e,
        }
    }

    /// Sort d'une ressource dont la place échoue par `e`.
    fn misplaced(&self, e: DirError) -> Fetch {
        match e {
            DirError::Io(e) if disk_full(&e) => self.fatal(self.no_space()),
            e => Fetch::Missing(misplaced(e)),
        }
    }

    /// `Err` si la copie est annulée. Une permission rendue pendant l'annulation ne dit rien de la
    /// place : à voir avant tout refus du budget.
    fn go_on(&self) -> Result<(), CopyError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(cancelled(&self.plan.origin));
        }
        if self.over.load(Ordering::SeqCst) {
            return Err(self.no_space());
        }
        Ok(())
    }

    /// Le fichier ouvert `file`, trouvé sous `name`, a été écrit par la copie : elle peut le remplacer
    /// ou le supprimer.
    fn proven(&self, name: &LocalName, file: &File) -> bool {
        Stamp::of(file).is_ok_and(|s| self.journal.holds(name, s))
    }

    /// Le fichier ordinaire `file` est à une place de la copie : écrite selon sa table, ou prouvée.
    fn ours(&self, name: &LocalName, file: &File) -> bool {
        self.old.contains_key(name) || self.proven(name, file)
    }

    /// Donne à `part` le nom `name`, noté d'abord au journal. `replace` : à la place du fichier de la
    /// copie, s'il y est, jugé de nouveau à l'instant, après la demande de place, qui peut durer ; prouvé,
    /// ou celui déjà jugé (`old`), inchangé.
    fn place(
        &self,
        part: Part,
        name: &LocalName,
        replace: bool,
        old: Option<&File>,
    ) -> Result<Placed, DirError> {
        let more = self.journal.record(name, Stamp::of(part.file())?)?;
        self.charge(more);
        let over = replace
            && match self.dir.read(name) {
                Ok(now)
                    if self.proven(name, &now) || old.is_some_and(|old| unchanged(old, &now)) =>
                {
                    true
                }
                Ok(_) => return Err(self.taken(name)),
                Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(e),
            };
        self.dir.commit(part, name, over)
    }

    /// Un fichier d'un autre programme est à la place `name`.
    fn taken(&self, name: &LocalName) -> DirError {
        DirError::Occupied {
            path: self.dir.shown().join(name.as_str()),
            folder: false,
        }
    }

    /// Juge le fichier de `len` octets déjà présent pour `item` d'après la taille qu'annonce le
    /// serveur ([`Shared::told`]). Sans taille à comparer, il est gardé, compté non vérifié.
    fn present(&self, item: &CopyItem, len: u64) -> Present {
        match self.told(item) {
            Told::Len(n) if n == len => Present::Keep,
            Told::Len(_) => Present::Stale,
            Told::Gone => Present::Gone,
            Told::Stop => Present::Stop,
            Told::Nothing => {
                self.unverified.fetch_add(1, Ordering::SeqCst);
                Present::Keep
            }
        }
    }

    /// Ce que le serveur annonce de `item` (`HEAD`). Celui dont [`MAX_HEAD_FAILURES`] `HEAD` d'affilée
    /// échouent n'est plus interrogé : muet, il coûterait un délai par fichier.
    fn told(&self, item: &CopyItem) -> Told {
        let origin = item.url.origin();
        let silent = locked(&self.head_failures).get(&origin).copied();
        if silent.unwrap_or(0) >= MAX_HEAD_FAILURES {
            return Told::Nothing;
        }
        match self.client.head(&item.url, &self.halt) {
            Ok(m) => {
                locked(&self.head_failures).remove(&origin);
                m.len.filter(|n| *n > 0).map_or(Told::Nothing, Told::Len)
            }
            Err(e) if e.kind == NetErrorKind::Cancelled => Told::Stop,
            // Réponse du serveur sur cette ressource : il répond aux `HEAD`.
            Err(e) if matches!(e.kind, NetErrorKind::Status(404 | 410)) => {
                locked(&self.head_failures).remove(&origin);
                Told::Gone
            }
            Err(_) => {
                *locked(&self.head_failures).entry(origin).or_default() += 1;
                Told::Nothing
            }
        }
    }

    /// Le corps de `item`, de `len` octets, fini par la fermeture de la connexion, est plus court qu'attendu,
    /// donc coupé : moins que ce qu'annonce `HEAD`, à défaut que ce que note la table. Sans rien à quoi le
    /// comparer, il passe pour entier. `None` : copie arrêtée.
    fn cut_short(&self, item: &CopyItem, len: u64) -> Option<bool> {
        let want = match self.told(item) {
            Told::Len(n) => Some(n),
            Told::Stop => return None,
            Told::Nothing | Told::Gone => self.old.get(&item.name).map(|(n, ..)| *n),
        };
        Some(want.is_some_and(|n| len < n))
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
            let _g = locked(&self.grow);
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

    /// `n` octets de place rendus (fichier retiré).
    fn refund(&self, n: u64) {
        self.written.fetch_sub(n, Ordering::SeqCst);
    }

    /// Compte le sous-dossier de `name`, à son premier fichier.
    fn charge_folder(&self, name: &LocalName) -> bool {
        let Some((folder, _)) = name.as_str().split_once('/') else {
            return true;
        };
        !locked(&self.folders).insert(folder.to_owned()) || self.charge(DISK_BLOCK)
    }

    /// Fichier partiel, annoncé au budget et compté pour un bloc.
    fn part(&self) -> Result<Part, DirError> {
        let part = self.dir.part()?;
        self.budget.opened(part.path(), part.file());
        // Un dépassement est vu par qui écrit ensuite.
        self.charge(DISK_BLOCK);
        Ok(part)
    }

    /// Un fichier partiel `path`, de `n` octets, qui n'aboutit pas : déjà supprimé, sa place est
    /// rendue.
    fn dropped(&self, path: &Path, n: u64) {
        self.budget.removed(path);
        self.refund(n + DISK_BLOCK);
    }

    /// Écrit un fichier entier : `text` le produit, `commit` lui donne son nom. Rend sa taille, et ce
    /// qui est posé.
    fn put(
        &self,
        text: &dyn Fn(&mut dyn Write) -> std::io::Result<()>,
        commit: &dyn Fn(Part) -> Result<Placed, DirError>,
    ) -> Result<(u64, Placed), CopyError> {
        self.go_on()?;
        let mut part = self.part().map_err(|e| self.failed(e))?;
        let path = part.path().to_owned();
        let mut out = Charged {
            file: part.file_mut(),
            sh: self,
            n: 0,
        };
        let done = {
            let mut buffered = BufWriter::with_capacity(64 << 10, &mut out);
            text(&mut buffered).and_then(|()| buffered.flush())
        };
        let n = out.n;
        let placed = done
            .map_err(CopyError::Io)
            .and_then(|()| self.go_on())
            .and_then(|()| commit(part).map_err(CopyError::from));
        match placed {
            Ok(placed) => {
                self.budget.kept(&path);
                Ok((n, placed))
            }
            Err(e) => {
                let e = self.go_on().err().unwrap_or_else(|| self.failed(e));
                self.dropped(&path, n);
                Err(e)
            }
        }
    }

    /// Écrit le manifeste ou l'original `name` ; `None` : il y est déjà, à l'octet près.
    fn put_page(&self, name: &LocalName, bytes: &[u8]) -> Result<Option<Placed>, CopyError> {
        let there = !self.fresh && self.page(name, bytes)?;
        if there {
            return Ok(None);
        }
        self.charge_folder(name);
        let put = self.put(&|w| w.write_all(bytes), &|p| {
            self.place(p, name, !self.fresh, None)
        })?;
        if locked(&self.damaged).remove(name) {
            self.repaired.fetch_add(1, Ordering::SeqCst);
        }
        Ok(Some(put.1))
    }

    /// Vrai si le manifeste ou l'original `name` est déjà `bytes` ; faux s'il est à écrire, à une place
    /// libre ou sur celui de la copie.
    fn page(&self, name: &LocalName, bytes: &[u8]) -> Result<bool, DirError> {
        match self.dir.read(name) {
            Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
            Ok(file) if same_bytes(&file, bytes) => Ok(true),
            Ok(file) if self.proven(name, &file) => Ok(false),
            Ok(_) => Err(self.taken(name)),
        }
    }

    /// `Occupied` si un fichier que la copie n'a pas écrit est à la place d'un manifeste ou d'un
    /// original : vu avant d'écrire, la copie d'avant reste entière.
    fn pages_free(&self) -> Result<(), CopyError> {
        for page in &self.plan.pages {
            self.go_on()?;
            for (name, bytes, fixed) in [
                (&page.line.original, &page.received[..], true),
                (&page.line.local, page.text.as_bytes(), self.same_choice),
            ] {
                self.adopt(name, bytes, fixed)?;
                self.page(name, bytes)?;
            }
        }
        Ok(())
    }

    /// Note au journal le fichier qui est à la place du manifeste `name`, si la table le dit écrit et que
    /// rien ne le prouve : abîmé, ou recopié sans ses dates. La table repasse « en cours » avant qu'il ne
    /// soit remplacé, et ne le dirait plus. `fixed` : son contenu devrait être `bytes`.
    fn adopt(&self, name: &LocalName, bytes: &[u8], fixed: bool) -> Result<(), CopyError> {
        if !self.old_pages.contains(name) {
            return Ok(());
        }
        // Absent, lien, dossier : jugés ensuite.
        let Ok(file) = self.dir.read(name) else {
            return Ok(());
        };
        if self.proven(name, &file) {
            return Ok(());
        }
        if fixed && !same_bytes(&file, bytes) {
            locked(&self.damaged).insert(name.clone());
        }
        let stamp = Stamp::of(&file).map_err(CopyError::Io)?;
        let more = self.journal.record(name, stamp);
        self.charge(more.map_err(|e| self.failed(CopyError::Io(e)))?);
        Ok(())
    }

    /// Écrit la table ; rend la place qu'elle occupe. `replace` : la copie en a déjà une.
    /// `InvalidInput` : elle serait illisible.
    fn put_table(&self, table: &Table, replace: bool) -> Result<u64, CopyError> {
        let commit = |p| self.dir.commit_table(p, replace);
        let (n, _) = self.put(&|w| write(table, w), &commit)?;
        Ok(n + DISK_BLOCK)
    }

    /// Copie arrêtée après sa table : réécrit celle-ci si un fichier étranger est à une place qu'elle dit
    /// attendue, ou à celle d'un manifeste : rouverte, la copie ne le lira pas comme le sien ; ou si un
    /// fichier a été remplacé, dont la taille n'est plus celle qu'elle note. `ends` : ce que cette
    /// exécution a reçu. Ni l'annulation ni le budget ne l'empêchent : elle prend la place de
    /// la table en cours. Un échec la laisse telle quelle ; le journal protège quand même ce fichier.
    fn note_foreign(&self, head: &Head, ends: &[Fetch]) {
        let mut table = self.table(head, &[]);
        table.head.done = false;
        let mut stale = false;
        for (e, end) in table.entries.iter_mut().zip(ends) {
            if let (
                Entry::Copied { len, last, .. },
                Fetch::Done {
                    len: new,
                    last: from,
                },
            ) = (e, end)
                && len != new
            {
                *len = *new;
                last.clone_from(from);
                stale = true;
            }
        }
        let never = AtomicBool::new(false);
        let foreign = set_apart(self, &mut table, ends, &never).unwrap_or(false);
        if !(foreign || stale) {
            return;
        }
        let Ok(mut part) = self.dir.part() else {
            return;
        };
        let path = part.path().to_owned();
        self.budget.opened(&path, part.file());
        let written = write(&table, BufWriter::with_capacity(64 << 10, part.file_mut()));
        let placed = if written.is_ok() {
            self.dir.commit_table(part, true).is_ok()
        } else {
            drop(part);
            false
        };
        if placed {
            self.budget.kept(&path);
        } else {
            self.budget.removed(&path);
        }
    }

    /// Copie d'une ressource ; le fichier d'une copie précédente est jugé d'abord ([`Shared::present`]).
    /// Périmé, il est remplacé une fois le nouveau corps reçu et reconnu ; une copie arrêtée, ou un échec
    /// qui peut n'être que passager, le garde (compté non vérifié). Si le serveur dit que la ressource
    /// n'existe plus (404, 410), il est retiré : la copie ne garde pas un ancien contenu pour une
    /// ressource qu'elle dit absente. Abîmé (pas de la taille notée, et pas de cette copie selon le
    /// journal), il est reçu de nouveau sans rien demander d'autre au serveur, et gardé si cela échoue.
    fn fetch(&self, item: &CopyItem) -> Fetch {
        let file = match self.dir.read(&item.name) {
            Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return self.body(item, None, false);
            }
            Err(e) => return self.unread(item, e),
            Ok(file) => file,
        };
        let len = match file.metadata() {
            Ok(m) => m.len(),
            Err(e) => return self.unread(item, DirError::Io(e)),
        };
        let proven = self.proven(&item.name, &file);
        let noted = self.old.get(&item.name).map(|(n, ..)| *n);
        if !proven {
            match noted {
                None => return self.misplaced(self.taken(&item.name)),
                Some(n) if n != len => return self.repair(item, &file),
                Some(_) => {}
            }
        }
        let keep = || {
            self.bytes.fetch_add(len, Ordering::SeqCst);
            let last = self.old.get(&item.name).map(|(_, _, last)| last);
            Fetch::Done {
                len,
                last: last.unwrap_or(&item.last).clone(),
            }
        };
        match self.present(item, len) {
            Present::Keep => return keep(),
            Present::Stop => return Fetch::Stop,
            // Confirmé par un `GET`, sauf si le fichier n'est pas à retirer.
            Present::Gone if !proven => {
                self.unverified.fetch_add(1, Ordering::SeqCst);
                return keep();
            }
            Present::Gone | Present::Stale => {}
        }
        let got = self.body(item, Some(&file), false);
        match &got {
            // Même taille qu'avant : la taille annoncée était fausse, elle ne prouvait rien.
            Fetch::Done { len: new, .. } if *new == len => {
                self.unverified.fetch_add(1, Ordering::SeqCst);
            }
            Fetch::Done { .. } => {
                self.replaced.fetch_add(1, Ordering::SeqCst);
            }
            Fetch::Missing(MissingReason::Unreachable(NetErrorKind::Status(404 | 410)))
                if proven =>
            {
                if self.proven(&item.name, &file) {
                    self.dir.remove_same(&item.name, &file);
                }
            }
            // La place n'est plus à la copie.
            Fetch::Missing(
                MissingReason::Link { .. }
                | MissingReason::Mount { .. }
                | MissingReason::Occupied { .. },
            )
            | Fetch::Damaged(_)
            | Fetch::Stop => {}
            Fetch::Missing(_) => {
                self.unverified.fetch_add(1, Ordering::SeqCst);
                return keep();
            }
        }
        got
    }

    /// Le fichier de `item` ne se lit pas (droits, panne, trop de fichiers ouverts) : s'il est à la copie,
    /// il le reste.
    fn unread(&self, item: &CopyItem, e: DirError) -> Fetch {
        match self.misplaced(e) {
            Fetch::Missing(reason) if !proves(&reason) && self.old.contains_key(&item.name) => {
                Fetch::Damaged(reason)
            }
            end => end,
        }
    }

    /// Reçoit de nouveau `item`, dont le fichier `file` est abîmé.
    fn repair(&self, item: &CopyItem, file: &File) -> Fetch {
        match self.body(item, Some(file), true) {
            // La place n'est plus à la copie.
            Fetch::Missing(reason) if !proves(&reason) => {
                let len = file.metadata().map_or(0, |m| m.len());
                self.bytes.fetch_add(len, Ordering::SeqCst);
                Fetch::Damaged(reason)
            }
            got => {
                if matches!(got, Fetch::Done { .. }) {
                    self.repaired.fetch_add(1, Ordering::SeqCst);
                }
                got
            }
        }
    }

    /// Transfert d'une ressource (`old` : à la place de ce fichier périmé, ou `damaged`). Le corps est écrit dans
    /// un fichier partiel à la racine de la copie ; son dossier n'est créé qu'une fois le corps reçu et
    /// reconnu.
    fn body(&self, item: &CopyItem, old: Option<&File>, damaged: bool) -> Fetch {
        let mut part = match self.part() {
            Ok(part) => part,
            Err(e) => return self.misplaced(e),
        };
        let path = part.path().to_owned();
        let per_file = if item.ranged {
            u64::MAX
        } else {
            MAX_SEGMENT_BYTES
        };
        let remaining = self
            .budget
            .ceiling()
            .saturating_sub(self.written.load(Ordering::SeqCst));
        // Une lecture plafonnée par le plus haut du budget (et non par le plafond d'un fichier)
        // qui le dépasse arrête la copie.
        let by_budget = remaining < per_file;
        let cap = per_file.min(remaining);
        let mut len = 0u64;
        let got = self.client.get_to(
            &item.url,
            part.file_mut(),
            cap,
            &self.halt,
            &mut |received, _| {
                self.add(i128::from(received) - i128::from(len));
                len = received;
                self.report();
                true
            },
        );
        let cut = match &got {
            Ok(meta) if meta.until_close => self.cut_short(item, len),
            _ => Some(false),
        };
        let refused = got
            .is_ok()
            .then(|| match cut {
                Some(true) => Some(MissingReason::Unreachable(NetErrorKind::Protocol)),
                _ => refused_body(part.file(), old, damaged.then_some(&item.name)),
            })
            .flatten();
        // Le fichier reste ouvert, donc verrouillé, jusqu'à son nom final ; supprimé, sa place est
        // rendue.
        let end = match got {
            Ok(_) if cut.is_none() => {
                drop(part);
                Fetch::Stop
            }
            Ok(meta) => match refused {
                Some(reason) => {
                    drop(part);
                    Fetch::Missing(reason)
                }
                None if !self.charge_folder(&item.name) || self.over.load(Ordering::SeqCst) => {
                    drop(part);
                    self.fatal(self.no_space())
                }
                None => match self.place(part, &item.name, old.is_some(), old) {
                    Ok(_) => {
                        self.budget.kept(&path);
                        let last = Some(meta.final_url)
                            .filter(|u| web(u) && u.as_str().len() <= MAX_URI_BYTES);
                        return Fetch::Done {
                            len,
                            last: last.unwrap_or_else(|| item.url.clone()),
                        };
                    }
                    Err(e) => self.misplaced(e),
                },
            },
            Err(e) => {
                drop(part);
                if self.over.load(Ordering::SeqCst)
                    || e.is_disk_full()
                    || (e.kind == NetErrorKind::TooLarge && by_budget)
                {
                    self.fatal(self.no_space())
                } else if self.cancel.load(Ordering::SeqCst) || self.halt.load(Ordering::SeqCst) {
                    Fetch::Stop
                } else if e.local_write().is_some() {
                    Fetch::Missing(MissingReason::Unwritable)
                } else {
                    Fetch::Missing(match e.kind {
                        NetErrorKind::TooLarge => MissingReason::TooLarge { limit: cap },
                        k => MissingReason::Unreachable(k),
                    })
                }
            }
        };
        self.add(-i128::from(len));
        self.dropped(&path, 0);
        end
    }

    /// Copie toutes les ressources du plan, `connections` au plus à la fois ; rend l'issue de chacune, à
    /// son rang ([`Fetch::Stop`] : pas traitée), et ce qui a arrêté la copie.
    fn fetch_all(&self, connections: usize) -> (Vec<Fetch>, Result<(), CopyError>) {
        let items = &self.plan.items;
        let next = AtomicUsize::new(0);
        let ends: Mutex<Vec<Fetch>> = Mutex::new(items.iter().map(|_| Fetch::Stop).collect());
        let finished = AtomicBool::new(false);
        let mut lost = false;
        std::thread::scope(|s| {
            // Surveillance : l'annulation lève le jeton des lectures.
            s.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    if self.cancel.load(Ordering::SeqCst) {
                        self.halt.store(true, Ordering::SeqCst);
                        break;
                    }
                    std::thread::sleep(WATCH);
                }
            });
            let worker = || {
                let _guard = HaltOnPanic(&self.halt);
                while !self.halt.load(Ordering::SeqCst) && !self.cancel.load(Ordering::SeqCst) {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(item) = items.get(i) else { break };
                    let end = self.fetch(item);
                    if matches!(end, Fetch::Stop) {
                        break;
                    }
                    locked(&ends)[i] = end;
                    self.one_done();
                }
            };
            let workers: Vec<_> = (0..connections.max(1).min(items.len()))
                .map(|_| s.spawn(worker))
                .collect();
            for w in workers {
                lost |= w.join().is_err();
            }
            finished.store(true, Ordering::SeqCst);
        });
        let ends = ends.into_inner().unwrap_or_else(PoisonError::into_inner);
        // Annulée : la permission rendue pendant la mesure de la place ne dit rien de la place.
        let stopped = if self.cancel.load(Ordering::SeqCst) {
            Err(cancelled(&self.plan.origin))
        } else if let Some(e) = locked(&self.fatal).take() {
            Err(e)
        } else if lost {
            // L'issue de sa ressource est inconnue.
            Err(CopyError::Io(std::io::Error::other(
                "fil de copie interrompu",
            )))
        } else {
            self.go_on()
        };
        (ends, stopped)
    }

    /// Table de la copie ; `ends` : l'issue de chaque ressource, vide tant que rien n'est reçu.
    fn table(&self, head: &Head, ends: &[Fetch]) -> Table {
        let plan = self.plan;
        let items = plan.items.iter().enumerate().map(|(i, item)| {
            let (local, url) = (item.name.clone(), item.url.clone());
            match ends.get(i) {
                Some(Fetch::Done { len, last }) => Entry::Copied {
                    local,
                    len: *len,
                    url,
                    last: last.clone(),
                },
                Some(Fetch::Missing(reason)) => Entry::Absent {
                    local,
                    why: why(reason),
                    last: url.clone(),
                    url,
                },
                // Déjà là : la table en cours le garde.
                Some(Fetch::Damaged(_) | Fetch::Stop) | None => match self.old.get(&local) {
                    Some((len, _, last)) => Entry::Copied {
                        local,
                        len: *len,
                        url,
                        last: last.clone(),
                    },
                    None => Entry::Expected { local, url },
                },
            }
        });
        let absent = plan.absent.iter().map(|a| Entry::Absent {
            local: a.name.clone(),
            why: a.why.clone(),
            url: a.url.clone(),
            last: a.url.clone(),
        });
        let uncopiable = plan.uncopiable.iter();
        let uncopiable = uncopiable.map(|u| Entry::Uncopiable { url: u.clone() });
        let remote = plan.remote.iter().map(|u| Entry::Remote { url: u.clone() });
        Table {
            head: Head {
                done: !ends.is_empty() || plan.items.is_empty(),
                ..head.clone()
            },
            entries: items
                .chain(absent)
                .chain(uncopiable)
                .chain(remote)
                .collect(),
        }
    }
}

/// Arrête les autres fils de la copie si le sien panique.
struct HaltOnPanic<'a>(&'a AtomicBool);

impl Drop for HaltOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

fn unwritable_table(e: &CopyError) -> bool {
    matches!(e, CopyError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput)
}

/// Quelque chose d'étranger, vu à cette place par la copie : ni un disque en panne, ni un droit refusé.
fn proves(reason: &MissingReason) -> bool {
    matches!(
        reason,
        MissingReason::Link { .. } | MissingReason::Mount { .. } | MissingReason::Occupied { .. }
    )
}

/// Si quelque chose est à la place `name`, lien compris.
fn taken(dir: &CopyDir, name: &LocalName) -> bool {
    !matches!(dir.read(name), Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Forme d'un nom où deux noms qu'un système de fichiers sans casse confond sont égaux.
fn folded(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Note dans la table en cours les places que tient un fichier étranger : une ligne « attendu », ou un
/// manifeste sans marque, le ferait lire comme celui de la copie. `ends` : issue connue de chaque
/// ressource. Rend vrai s'il y en a. Une place que le système refuse de lire (droits, panne, trop de
/// fichiers ouverts) ne prouve rien : sa ligne reste.
fn set_apart(
    sh: &Shared<'_>,
    table: &mut Table,
    ends: &[Fetch],
    cancel: &AtomicBool,
) -> Result<bool, CopyError> {
    let stop = || cancelled(&sh.plan.origin);
    let mut ticker = Ticker { n: 0, cancel };
    let mut there: HashSet<String> = HashSet::new();
    let mut over = false;
    sh.dir.visit(&mut |name| {
        there.insert(folded(&name));
        over = ticker.tick();
        !over
    })?;
    if over {
        return Err(stop());
    }
    // La liste écarte les places libres ; le système de fichiers décide des autres.
    let present = |n: &LocalName| {
        let n = n.as_str();
        let folder = n.split_once('/').is_some_and(|(f, _)| there.contains(f));
        there.contains(n) || folder
    };
    let mut found = false;
    // Les ressources d'abord, dans l'ordre du plan.
    for (i, e) in table.entries.iter_mut().enumerate() {
        if ticker.tick() {
            return Err(stop());
        }
        let (Entry::Expected { local, url } | Entry::Copied { local, url, .. }) = e else {
            continue;
        };
        let foreign = match ends.get(i) {
            Some(Fetch::Done { .. } | Fetch::Damaged(_)) => false,
            Some(Fetch::Missing(reason)) => proves(reason) && taken(sh.dir, local),
            Some(Fetch::Stop) | None => {
                present(local)
                    && match sh.dir.read(local) {
                        Ok(file) => !sh.ours(local, &file),
                        Err(DirError::Io(_)) => false,
                        Err(_) => true,
                    }
            }
        };
        if foreign {
            found = true;
            *e = Entry::Absent {
                local: local.clone(),
                why: Why::Place,
                url: url.clone(),
                last: url.clone(),
            };
        }
    }
    for page in &sh.plan.pages {
        if matches!(
            sh.page(&page.line.local, page.text.as_bytes()),
            Err(DirError::Occupied { .. } | DirError::Link { .. } | DirError::Mount { .. })
        ) {
            found = true;
            let local = page.line.local.clone();
            table.entries.push(Entry::Foreign { local });
        }
    }
    Ok(found)
}

/// Ce que dit la table d'une copie à compléter ; `Occupied` si le dossier n'est pas une copie que le
/// plan complète : autre adresse, autres manifestes, choix plus étroit, ou autres noms ; `LostPlaylist` si
/// le serveur n'a pas rendu une de ses playlists.
fn listed(dir: &CopyDir, plan: &CopyPlan, cancel: &AtomicBool) -> Result<Old, CopyError> {
    let other = || CopyError::Occupied {
        path: dir.shown().to_owned(),
        folder: true,
    };
    let table = match dir.read_table() {
        Ok(file) => read(BufReader::new(Watched(file, cancel))),
        Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(other()),
        Err(e) => return Err(e.into()),
    };
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
    }
    let Read::Good(Table { head, entries }) = table else {
        return Err(other());
    };
    if !same_manifests(plan, dir.shown(), &head)? || !plan.choice.covers(&head.choice) {
        return Err(other());
    }
    let mut out = Old::default();
    let locals = head.manifests.iter().filter(|_| head.done);
    let originals = head.manifests.iter().map(|m| m.original.clone());
    out.pages = originals.chain(locals.map(|m| m.local.clone())).collect();
    out.choice = Some(head.choice.clone());
    let mut folder = |name: &LocalName| {
        if let Some((folder, _)) = name.as_str().split_once('/')
            && !out.folders.contains(folder)
        {
            out.folders.insert(folder.to_owned());
        }
    };
    for m in &head.manifests {
        folder(&m.local);
        folder(&m.original);
    }
    let mut ticker = Ticker { n: 0, cancel };
    let mut urls: HashMap<LocalName, Url> = HashMap::new();
    for e in entries {
        if ticker.tick() {
            return Err(cancelled(&plan.origin));
        }
        match e {
            Entry::Copied {
                local,
                len,
                url,
                last,
            } => {
                folder(&local);
                out.copied.insert(local, (len, url, last));
            }
            Entry::Expected { local, url } => {
                folder(&local);
                urls.insert(local, url);
            }
            Entry::Absent { .. } | Entry::Uncopiable { .. } | Entry::Remote { .. } => {}
            Entry::Foreign { local } => {
                out.pages.remove(&local);
            }
        }
    }
    // Un nom désigne la même adresse qu'avant, sinon son fichier passerait pour une autre ressource.
    for item in &plan.items {
        if ticker.tick() {
            return Err(cancelled(&plan.origin));
        }
        let copied = out.copied.get(&item.name).map(|(_, url, _)| url);
        let before = copied.or_else(|| urls.get(&item.name));
        if before.is_some_and(|url| key(url) != key(&item.url)) {
            return Err(other());
        }
    }
    Ok(out)
}

/// Fichiers du dossier que ni la table ni le bilan ne citent : [`MAX_FOREIGN_LISTED`] au plus, et le
/// compte des autres. La copie est faite : une annulation ou un dossier illisible n'arrête que la liste.
fn unknown_files(sh: &Shared<'_>) -> (Vec<String>, u64) {
    let pages = sh.plan.pages.iter().map(|p| &p.line);
    let pages = pages.flat_map(|l| [&l.local, &l.original]);
    let items = sh.plan.items.iter().map(|i| &i.name);
    let known: HashSet<&str> = pages.chain(items).map(LocalName::as_str).collect();
    let (mut list, mut more) = (Vec::new(), 0u64);
    let mut ticker = Ticker {
        n: 0,
        cancel: sh.cancel,
    };
    let _ = sh.dir.visit(&mut |name| {
        if known.contains(name.as_str()) {
        } else if list.len() < MAX_FOREIGN_LISTED {
            list.push(name);
        } else {
            more += 1;
        }
        !ticker.tick()
    });
    list.sort_unstable();
    (list, more)
}

/// Exécute le plan sous `dest` (dossier existant, résolu une fois au départ :
/// [`super::resolve_destination`]), dans le dossier que dit `target` : parallèle (au plus
/// `connections`), dans `budget` (place occupée comptée par blocs du disque, permission demandée au
/// fil des écritures ; chaque lecture plafonnée au plus haut du budget). Annulée ou à court de place,
/// une copie garde ses fichiers complets et sa table reste `en-cours`.
///
/// # Errors
/// `Location`, avant toute écriture, si la destination est refusée ([`super::check_destination`]) ;
/// `Net` de genre `Cancelled` si `cancel` est levé ; `NoSpace` au-delà du budget ou disque plein ;
/// `Busy` si une autre copie s'écrit dans le dossier ; `Link`, `Occupied` ou `Mount` si autre chose
/// tient la place d'un manifeste, d'un original, de la table ou du verrou, ou si le dossier à compléter
/// n'est pas une copie que le plan complète ; `ManifestBudget` si la table ne peut pas décrire la copie ; `Io`.
#[allow(clippy::too_many_arguments)] // ce que la copie lit, où elle écrit, et ses bornes
pub fn run_copy(
    client: &HttpClient,
    plan: &CopyPlan,
    dest: &Path,
    target: &CopyTarget,
    connections: usize,
    budget: &dyn CopyBudget,
    cancel: &AtomicBool,
    progress: &(dyn Fn(CopyProgress) + Sync),
) -> Result<CopyOutcome, CopyError> {
    // Résolue une fois : le contrôle, les écritures et le dossier rendu partent du même chemin.
    let dest = place::resolved(dest).map_err(CopyError::Io)?;
    place::check(plan.format, &dest)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(&plan.origin));
    }
    let (dir, fresh) = match target {
        CopyTarget::New(name) => (CopyDir::create(&dest, name)?.0, true),
        CopyTarget::Existing(path) => {
            // Le dossier lui-même n'est pas résolu : un lien à sa place est refusé.
            let path = match (path.parent(), path.file_name()) {
                (Some(up), Some(name)) => place::resolved(up).map_err(CopyError::Io)?.join(name),
                _ => path.clone(),
            };
            place::check(plan.format, &path)?;
            (CopyDir::open(&path)?, false)
        }
    };
    let made = Mutex::new(Some(Vec::new()));
    let out = in_folder(
        client,
        plan,
        &dir,
        fresh,
        connections,
        budget,
        cancel,
        progress,
        &made,
    );
    // Rien n'est décrit par une table : rien n'est laissé, sauf à qui l'a verrouillé avant nous.
    if out
        .as_ref()
        .is_err_and(|e| !matches!(e, CopyError::Busy { .. }))
        && fresh
        && let Some(made) = locked(&made).take()
    {
        dir.discard(&made);
    }
    out
}

/// [`run_copy`] dans `dir` ; `made` : originaux posés, `None` dès que la table les décrit.
#[allow(clippy::too_many_arguments)]
fn in_folder(
    client: &HttpClient,
    plan: &CopyPlan,
    dir: &CopyDir,
    fresh: bool,
    connections: usize,
    budget: &dyn CopyBudget,
    cancel: &AtomicBool,
    progress: &(dyn Fn(CopyProgress) + Sync),
    made: &Mutex<Option<Vec<Placed>>>,
) -> Result<CopyOutcome, CopyError> {
    if !fresh {
        // Avant le verrou, qui écrit : un dossier ordinaire n'est pas touché.
        listed(dir, plan, cancel)?;
    }
    let lock = dir.lock()?;
    budget.folder(dir.shown());
    let old = if fresh {
        None
    } else {
        sweep_orphan_parts(dir);
        Some(listed(dir, plan, cancel)?)
    };
    let journal = Journal::open(dir.lock_file(lock.as_ref())?, cancel);
    let journal = journal.map_err(|e| match e {
        Refusal::Cancelled => cancelled(&plan.origin),
        Refusal::Io(e) => CopyError::Io(e),
        Refusal::Foreign => CopyError::Occupied {
            path: dir.lock_path(),
            folder: false,
        },
    })?;
    let of = (client, dir, plan);
    let sh = Shared::new(of, (old, journal), budget, cancel, progress);
    // Le journal grandit pendant la copie : elle le compte en entier, avant comme pendant.
    let path = dir.lock_path();
    budget.opened(&path, sh.journal.file());
    let _counted = Counted(budget, path);
    sh.charge(DISK_BLOCK + sh.journal.len());
    if fresh {
        // Le dossier.
        sh.charge(DISK_BLOCK);
    } else {
        sh.pages_free()?;
    }
    for page in &plan.pages {
        let placed = sh.put_page(&page.line.original, &page.received)?;
        if let Some(made) = locked(made).as_mut() {
            made.extend(placed);
        }
    }
    let head = Head {
        done: false,
        format: plan.format,
        url: plan.origin.clone(),
        at: plan.at.unwrap_or_else(|| SystemClock.now()),
        live: plan.live,
        choice: plan.choice.clone(),
        manifests: plan.pages.iter().map(|p| p.line.clone()).collect(),
    };
    let mut started = sh.table(&head, &[]);
    started.head.done = false;
    if !fresh {
        set_apart(&sh, &mut started, &[], cancel)?;
    }
    let old = sh.put_table(&started, !fresh).map_err(|e| {
        if unwritable_table(&e) {
            over(BudgetCause::Plan, plan.narrowable())
        } else {
            e
        }
    })?;
    drop(started);
    locked(made).take();

    let (ends, fetched) = sh.fetch_all(connections);
    if let Err(e) = fetched.and_then(|()| finish(&sh, &head, &ends)) {
        sh.note_foreign(&head, &ends);
        return Err(e);
    }
    sh.refund(old);
    sh.report();

    let mut missing = MissingList {
        seen: plan.missing.iter().map(|m| fnv1a(m.url.as_str())).collect(),
        list: plan.missing.clone(),
        more: plan.missing_more,
    };
    for (item, end) in plan.items.iter().zip(ends) {
        match end {
            Fetch::Missing(reason) => missing.push(item.url.clone(), reason),
            Fetch::Damaged(reason) => missing.kept(item.url.clone(), reason),
            Fetch::Done { .. } | Fetch::Stop => {}
        }
    }
    let (foreign, foreign_more) = unknown_files(&sh);
    let root = plan.pages.first().map(|p| p.line.local.as_str());
    Ok(CopyOutcome {
        folder: dir.shown().to_owned(),
        manifest: dir.shown().join(root.unwrap_or_default()),
        missing: missing.list,
        missing_more: missing.more,
        live: plan.live,
        online: plan.online,
        replaced: sh.replaced.load(Ordering::SeqCst),
        unverified: sh.unverified.load(Ordering::SeqCst),
        repaired: sh.repaired.load(Ordering::SeqCst),
        foreign,
        foreign_more,
    })
}

/// Fichier que le budget suit, rendu à la fin : il en garde un descripteur, et avec lui le verrou.
struct Counted<'a>(&'a dyn CopyBudget, PathBuf);

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.kept(&self.1);
    }
}

/// Manifestes réécrits, puis table finie.
fn finish(sh: &Shared<'_>, head: &Head, ends: &[Fetch]) -> Result<(), CopyError> {
    // La racine en dernier.
    let all = &sh.plan.pages;
    for page in all.iter().skip(1).chain(all.first()) {
        sh.put_page(&page.line.local, page.text.as_bytes())?;
        sh.one_done();
    }
    let mut table = sh.table(head, ends);
    match sh.put_table(&table, true) {
        // Adresses finales trop longues, toutes ensemble : la table s'en passe.
        Err(e) if unwritable_table(&e) => {
            for e in &mut table.entries {
                if let Entry::Copied { url, last, .. } = e {
                    last.clone_from(url);
                }
            }
            sh.put_table(&table, true)?;
        }
        done => {
            done?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ott::copy::{CopyChoice, CopyKind, ManifestKind, table::TableChoice};

    /// Corps reçu à la place d'un fichier abîmé, jugé sur le type que dit son nom.
    #[test]
    fn a_repair_wants_the_expected_type() {
        let page = b"<!DOCTYPE HTML><HTML><p><tt>404</tt></HTML>";
        let (vtt, ttml) = (b"WEBVTT\n\n", b"<?xml version=\"1.0\"?><tt xmlns=\"u\"/>");
        let key = [0x12, 0x00, 0xff, 0x80];
        // Sous-titre dont la tête ne dit pas le type : long commentaire, en-tête absent.
        let odd = b"<?xml version=\"1.0\"?><!-- long -->";
        for (ext, refused, kept) in [
            ("ts", vec![&page[..], b"", b"{}", vtt], vec![&key[..]]),
            (
                "vtt",
                vec![&page[..], b"", b"{}", ttml],
                vec![&vtt[..], &key, b"00:01.000 --> 00:02.000\nA"],
            ),
            (
                "ttml",
                vec![&page[..], b"", b"{}", vtt],
                vec![&ttml[..], &key, odd],
            ),
            (
                "bin",
                vec![&page[..], b"", b"{}"],
                vec![&vtt[..], ttml, &key],
            ),
        ] {
            let name = LocalName::parse(&format!("v1/seg-00001.{ext}")).unwrap();
            for body in refused {
                assert!(unexpected(&name, body), "{ext} {body:?}");
            }
            for body in kept {
                assert!(!unexpected(&name, body), "{ext} {body:?}");
            }
        }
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
            last: url.clone(),
            name: LocalName::parse("v1/seg-00001.ts").unwrap(),
            kind: CopyKind::Segment,
            ranged: false,
        };
        let plan = CopyPlan {
            uncopiable: Vec::new(),
            format: ManifestKind::Hls,
            items: vec![item.clone()],
            pages: Vec::new(),
            choice: TableChoice::Hls(CopyChoice::default()),
            remote: Vec::new(),
            absent: Vec::new(),
            estimate_bytes: 0,
            live: false,
            origin: url,
            missing: Vec::new(),
            missing_more: 0,
            variants: Vec::new(),
            reps: Vec::new(),
            online: 0,
            xlinks: 0,
            at: None,
        };
        let dest = tempfile::tempdir().unwrap();
        let dir = CopyDir::open(dest.path()).unwrap();
        let client = HttpClient::new(ma_net::HttpConfig::default()).unwrap();
        let cancel = AtomicBool::new(false);
        let budget = 1u64 << 20;
        let of = (&client, &dir, &plan);
        let journal = Journal::open(tempfile::tempfile().unwrap(), &cancel).unwrap();
        let sh = Shared::new(of, (None, journal), &budget, &cancel, &|_| {});
        sh.over.store(true, Ordering::SeqCst);
        assert!(matches!(sh.fetch(&item), Fetch::Stop));
        let fatal = locked(&sh.fatal).take();
        assert!(matches!(fatal, Some(CopyError::NoSpace { .. })));
        // Ni fichier, ni partiel, ni dossier.
        assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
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
        assert_eq!(
            refused_body(&f, None, None),
            Some(MissingReason::Unwritable)
        );
    }

    /// La raison d'un segment sans fichier nomme ce qui tient sa place.
    #[ma_trace::covers("COPY.SAFE.01")]
    #[test]
    fn a_misplaced_segment_keeps_its_cause() {
        let path = PathBuf::from("v1");
        let mount = DirError::Mount { path: path.clone() };
        assert_eq!(
            misplaced(mount),
            MissingReason::Mount { path: path.clone() }
        );
        let link = DirError::Link {
            path: path.clone(),
            outside: true,
        };
        let outside = true;
        assert_eq!(misplaced(link), MissingReason::Link { path, outside });
        let io = DirError::Io(std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(misplaced(io), MissingReason::Unwritable);
    }

    /// Sans casse, deux noms qu'un système de fichiers confond se retrouvent.
    #[ma_trace::covers("COPY.SAFE.01")]
    #[test]
    fn names_are_folded_like_a_caseless_disk() {
        for (a, b) in [("V1/Seg-00001.TS", "v1/seg-00001.ts"), ("\u{17f}eg", "SEG")] {
            assert_eq!(folded(a), folded(b));
        }
        assert_ne!(folded("v1"), folded("v2"));
    }

    /// Un corps n'est refusé que s'il perd ce que l'ancien avait.
    #[ma_trace::covers("COPY.RESUME.01")]
    #[test]
    fn only_a_lost_type_is_degraded() {
        let (ts, page) = ([0x47u8; 376], b"<html>panne</html>".as_slice());
        let opaque = [0x47, 0x9c, 0x01, 0xff, 0x00];
        assert!(degraded(&ts, page) && degraded(&ts, &opaque) && degraded(&opaque, page));
        assert!(!degraded(&ts, &ts) && !degraded(&opaque, &ts) && !degraded(&opaque, &opaque));
        // Sous-titres : du texte remplacé par du texte.
        assert!(!degraded(b"1\n00:00:01,000 --> 00:00:02,000\n", b"2\n"));
    }
}
