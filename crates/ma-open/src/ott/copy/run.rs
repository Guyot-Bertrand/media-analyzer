//! Exécution d'un plan de copie ([`run_copy`]) : tout s'écrit dans un dossier tenu ouvert et
//! verrouillé ([`super::dir`]), sous les seuls noms du plan.
//!
//! Ordre : dossier et verrou ; originaux ; table `en-cours`, toutes ses lignes attendues ;
//! ressources, en parallèle ; manifestes réécrits, la racine en dernier ; table `finie`. Le manifeste à
//! ouvrir n'existe donc que si tout ce qu'il cite a été traité, et une copie arrêtée se reconnaît à sa
//! table. Arrêtée avant sa table, une copie neuve ne laisse rien ; après, sa table note les fichiers
//! étrangers vus à ses places ([`Shared::note_foreign`]).

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ma_io::NetErrorKind;
use ma_net::HttpClient;
use url::Url;

use super::dir::{CopyDir, DirError, Part, Placed};
use super::names::{CopyName, LocalName};
use super::table::{Entry, Head, Read, Table, Why, read, write};
use super::{
    BudgetCause, CopyError, CopyItem, CopyOutcome, CopyPlan, CopyProgress, MAX_URI_BYTES,
    MissingList, MissingReason, WATCH, cancelled, fnv1a, head_of, is_manifest, over, place,
    sweep_orphan_parts, web,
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
    /// Dossier d'une copie du même manifeste, à compléter : seuls les fichiers de sa table peuvent y
    /// être remplacés.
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

/// Issue d'une ressource du plan.
enum Fetch {
    /// `len` octets reçus de l'adresse finale `last`, ou gardés d'une copie précédente.
    Done {
        len: u64,
        last: Url,
    },
    Missing(MissingReason),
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
}

/// Ce qu'une copie à compléter a déjà : ses fichiers, et l'adresse finale de ses ressources. Rien
/// d'autre du dossier n'est remplacé.
type Listed = HashMap<LocalName, Option<Url>>;

/// État partagé d'une copie.
struct Shared<'a> {
    client: &'a HttpClient,
    plan: &'a CopyPlan,
    dir: &'a CopyDir,
    listed: Listed,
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
    /// [`CopyOutcome::replaced`] et [`CopyOutcome::unverified`].
    replaced: AtomicU32,
    unverified: AtomicU32,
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
/// d'un init, ou un corps illisible, donc impossible à juger ; `None` : gardé.
fn refused_body(file: &File) -> Option<MissingReason> {
    match head_of(file) {
        Ok(head) => is_manifest(&head).then_some(MissingReason::NotMedia),
        Err(_) => Some(MissingReason::Unwritable),
    }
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
        listed: Listed,
        budget: &'a dyn CopyBudget,
        cancel: &'a AtomicBool,
        progress: &'a (dyn Fn(CopyProgress) + Sync),
    ) -> Shared<'a> {
        // Dossiers déjà là : leur place n'est pas celle de cette exécution.
        let folders = listed.keys().filter_map(|n| n.as_str().split_once('/'));
        Shared {
            client,
            plan,
            dir,
            folders: Mutex::new(folders.map(|(f, _)| f.to_owned()).collect()),
            listed,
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

    /// Juge le fichier de `len` octets déjà présent pour `item` d'après la taille qu'annonce le
    /// serveur (`HEAD`). Une taille que le serveur ne donne pas fait garder le fichier, compté non
    /// vérifié. Un serveur dont [`MAX_HEAD_FAILURES`] `HEAD` d'affilée échouent n'est plus interrogé :
    /// muet, il coûterait un délai par fichier.
    fn present(&self, item: &CopyItem, len: u64) -> Present {
        let origin = item.url.origin();
        let silent = locked(&self.head_failures).get(&origin).copied();
        if silent.unwrap_or(0) < MAX_HEAD_FAILURES {
            match self.client.head(&item.url, &self.halt) {
                Ok(m) => {
                    locked(&self.head_failures).remove(&origin);
                    match m.len {
                        Some(n) if n == len => return Present::Keep,
                        Some(_) => return Present::Stale,
                        None => {}
                    }
                }
                Err(e) if e.kind == NetErrorKind::Cancelled => return Present::Stop,
                // Réponse du serveur sur cette ressource : il répond aux `HEAD`.
                Err(e) if matches!(e.kind, NetErrorKind::Status(404 | 410)) => {
                    locked(&self.head_failures).remove(&origin);
                }
                Err(_) => *locked(&self.head_failures).entry(origin).or_default() += 1,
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

    /// Écrit le manifeste ou l'original `name`.
    fn put_page(&self, name: &LocalName, bytes: &[u8]) -> Result<Placed, CopyError> {
        self.charge_folder(name);
        let replace = self.listed.contains_key(name);
        let put = self.put(&|w| w.write_all(bytes), &|p| {
            self.dir.commit(p, name, replace)
        })?;
        Ok(put.1)
    }

    /// Écrit la table ; rend la place qu'elle occupe. `replace` : la copie en a déjà une.
    /// `InvalidInput` : elle serait illisible.
    fn put_table(&self, table: &Table, replace: bool) -> Result<u64, CopyError> {
        let commit = |p| self.dir.commit_table(p, replace);
        let (n, _) = self.put(&|w| write(table, w), &commit)?;
        Ok(n + DISK_BLOCK)
    }

    /// Copie arrêtée après sa table : réécrit celle-ci si un fichier étranger est à une place qu'elle dit
    /// attendue, ou à celle d'un manifeste ; sans quoi la reprise le remplacerait. `ends`, `pages` : ce
    /// que cette exécution a écrit. Ni l'annulation ni le budget ne l'empêchent : elle prend la place de
    /// la table en cours. Un échec la laisse telle quelle.
    fn note_foreign(&self, head: &Head, ends: &[Fetch], pages: &HashSet<LocalName>) {
        let mut table = self.table(head, &[]);
        table.head.done = false;
        if !set_apart(self, &mut table, ends, pages).unwrap_or(false) {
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

    /// Copie d'une ressource ; celle d'une copie précédente est jugée d'abord ([`Shared::present`]).
    /// Périmée, elle est remplacée une fois le nouveau corps reçu et reconnu ; une copie arrêtée la
    /// garde. Si la ressource est finalement absente, elle est retirée : la copie ne garde jamais un
    /// ancien contenu pour une ressource qu'elle dit absente.
    fn fetch(&self, item: &CopyItem) -> Fetch {
        let old = match self.dir.read(&item.name) {
            Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return self.body(item, false);
            }
            Err(e) => return self.misplaced(e),
            Ok(file) => file.metadata().map_or(0, |m| m.len()),
        };
        let Some(last) = self.listed.get(&item.name) else {
            let path = self.dir.shown().join(item.name.as_str());
            return Fetch::Missing(MissingReason::Occupied { path });
        };
        match self.present(item, old) {
            Present::Keep => {
                self.bytes.fetch_add(old, Ordering::SeqCst);
                return Fetch::Done {
                    len: old,
                    last: last.clone().unwrap_or_else(|| item.last.clone()),
                };
            }
            Present::Stop => return Fetch::Stop,
            Present::Stale => {}
        }
        let got = self.body(item, true);
        match &got {
            // Même taille qu'avant : la taille annoncée était fausse, elle ne prouvait rien.
            Fetch::Done { len, .. } if *len == old => {
                self.unverified.fetch_add(1, Ordering::SeqCst);
            }
            Fetch::Done { .. } => {
                self.replaced.fetch_add(1, Ordering::SeqCst);
            }
            Fetch::Missing(_) => {
                let _ = self.dir.remove(&item.name);
            }
            Fetch::Stop => {}
        }
        got
    }

    /// Transfert d'une ressource (`replace` : à la place d'un fichier périmé). Le corps est écrit dans
    /// un fichier partiel à la racine de la copie ; son dossier n'est créé qu'une fois le corps reçu et
    /// reconnu.
    fn body(&self, item: &CopyItem, replace: bool) -> Fetch {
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
        let refused = got.is_ok().then(|| refused_body(part.file())).flatten();
        // Le fichier reste ouvert, donc verrouillé, jusqu'à son nom final ; supprimé, sa place est
        // rendue.
        let end = match got {
            Ok(meta) => match refused {
                Some(reason) => {
                    drop(part);
                    Fetch::Missing(reason)
                }
                None if !self.charge_folder(&item.name) || self.over.load(Ordering::SeqCst) => {
                    drop(part);
                    self.fatal(self.no_space())
                }
                None => match self.dir.commit(part, &item.name, replace) {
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
                Some(Fetch::Stop) | None => Entry::Expected { local, url },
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

/// Si quelque chose est à la place `name`, lien compris.
fn taken(dir: &CopyDir, name: &LocalName) -> bool {
    !matches!(dir.read(name), Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
}

/// `Occupied` si un fichier que la copie n'a pas écrit est à la place d'un manifeste ou d'un original :
/// vu avant d'écrire, la table en cours les citerait comme siens.
fn pages_free(dir: &CopyDir, plan: &CopyPlan, listed: &Listed) -> Result<(), CopyError> {
    let names = plan.pages.iter().map(|p| &p.line);
    for name in names.flat_map(|l| [&l.local, &l.original]) {
        if !listed.contains_key(name) && taken(dir, name) {
            return Err(CopyError::Occupied {
                path: dir.shown().join(name.as_str()),
                folder: false,
            });
        }
    }
    Ok(())
}

/// Note dans la table en cours les places que tient un fichier étranger : ni cité par la copie d'avant,
/// ni écrit par cette exécution (`ends`, `pages`). Une ligne « attendu », ou un manifeste sans marque,
/// dirait à la prochaine reprise que ce fichier est à la copie. Rend vrai s'il y en a.
fn set_apart(
    sh: &Shared<'_>,
    table: &mut Table,
    ends: &[Fetch],
    pages: &HashSet<LocalName>,
) -> Result<bool, DirError> {
    let there: HashSet<String> = sh.dir.files(usize::MAX)?.into_iter().collect();
    let foreign = |n: &LocalName| there.contains(n.as_str()) && !sh.listed.contains_key(n);
    let mut found = false;
    // Les ressources d'abord, dans l'ordre du plan.
    for (i, e) in table.entries.iter_mut().enumerate() {
        if let Entry::Expected { local, url } = e
            && !matches!(ends.get(i), Some(Fetch::Done { .. }))
            && foreign(local)
        {
            found = true;
            *e = Entry::Absent {
                local: local.clone(),
                why: Why::Place,
                url: url.clone(),
                last: url.clone(),
            };
        }
    }
    for line in sh.plan.pages.iter().map(|p| &p.line) {
        if foreign(&line.local) && !pages.contains(&line.local) {
            found = true;
            let local = line.local.clone();
            table.entries.push(Entry::Foreign { local });
        }
    }
    Ok(found)
}

/// Fichiers d'une copie à compléter, d'après sa table ; `Occupied` si le dossier n'est pas une copie
/// du manifeste du plan.
fn listed(dir: &CopyDir, plan: &CopyPlan) -> Result<Listed, CopyError> {
    let other = || CopyError::Occupied {
        path: dir.shown().to_owned(),
        folder: true,
    };
    let table = match dir.read_table() {
        Ok(file) => read(BufReader::new(file)),
        Err(DirError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(other()),
        Err(e) => return Err(e.into()),
    };
    let Read::Good(table) = table else {
        return Err(other());
    };
    if table.head.url != plan.origin || table.head.format != plan.format {
        return Err(other());
    }
    let mut out = Listed::new();
    for m in table.head.manifests {
        out.insert(m.local, None);
        out.insert(m.original, None);
    }
    for e in table.entries {
        match e {
            Entry::Copied { local, last, .. } => {
                out.insert(local, Some(last));
            }
            Entry::Expected { local, .. } => {
                out.insert(local, None);
            }
            // La copie n'a pas de fichier là : s'il y en a un, il n'est pas d'elle.
            Entry::Absent { .. } | Entry::Uncopiable { .. } | Entry::Remote { .. } => {}
            // Après les manifestes, dont il cite le nom.
            Entry::Foreign { local } => {
                out.remove(&local);
            }
        }
    }
    Ok(out)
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
/// tient la place d'un manifeste, d'un original ou de la table, ou si le dossier à compléter n'est pas
/// une copie du même manifeste ; `ManifestBudget` si la table ne peut pas décrire la copie ; `Io`.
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
        listed(dir, plan)?;
    }
    let _lock = dir.lock()?;
    let listed = if fresh {
        Listed::new()
    } else {
        sweep_orphan_parts(dir.shown());
        listed(dir, plan)?
    };
    if !fresh {
        pages_free(dir, plan, &listed)?;
    }
    let sh = Shared::new((client, dir, plan), listed, budget, cancel, progress);
    if fresh {
        // Le dossier et le verrou.
        sh.charge(2 * DISK_BLOCK);
    }
    for page in &plan.pages {
        let placed = sh.put_page(&page.line.original, &page.received)?;
        if let Some(made) = locked(made).as_mut() {
            made.push(placed);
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
        set_apart(&sh, &mut started, &[], &HashSet::new())?;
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
    let mut pages = HashSet::new();
    if let Err(e) = fetched.and_then(|()| finish(&sh, &head, &ends, &mut pages)) {
        sh.note_foreign(&head, &ends, &pages);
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
        if let Fetch::Missing(reason) = end {
            missing.push(item.url.clone(), reason);
        }
    }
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
        foreign: Vec::new(),
        foreign_more: 0,
    })
}

/// Manifestes réécrits, notés dans `pages` une fois posés, puis table finie.
fn finish(
    sh: &Shared<'_>,
    head: &Head,
    ends: &[Fetch],
    pages: &mut HashSet<LocalName>,
) -> Result<(), CopyError> {
    // La racine en dernier.
    let all = &sh.plan.pages;
    for page in all.iter().skip(1).chain(all.first()) {
        sh.put_page(&page.line.local, page.text.as_bytes())?;
        pages.insert(page.line.local.clone());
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
        let sh = Shared::new(of, Listed::new(), &budget, &cancel, &|_| {});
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
        assert_eq!(refused_body(&f), Some(MissingReason::Unwritable));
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
}
