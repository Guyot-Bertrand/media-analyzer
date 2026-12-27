//! Fichier TS ouvert sur sa base de travail : cache de blocs partagé, index en construction
//! (fil `ma-index`), messages de l'indexation dans la base ([`Store::message_sink`]).
//!
//! [`TsFile`] est la brique commune des ouvertures (`TsAuSource::open*`, ouverture asynchrone de
//! `ma-open`) : une seule attente de la 1re image ([`TsFile::wait_first_frame`], réveillée par
//! chaque publication de l'index, sans sondage), une seule séquence de démarrage
//! ([`TsFile::start`]). La ressource lue est toute [`Source`] : fichier, ressource HTTP, source
//! segmentée.
//!
//! # Abandon et suppression de la base
//!
//! `Drop` annule l'indexation **sans attendre** son fil (C12) et ne supprime jamais une base
//! fournie par l'appelant ([`TsFile::start`], `TsAuSource::open_in`…) : elle lui appartient, son
//! rapport reste lisible ; l'abandon explicite est [`TsFile::abandon`]. Une base créée en interne
//! (`TsAuSource::open`, `open_progressive`) est supprimée quand le fichier et sa dernière source
//! ont disparu : un jeton ([`BaseGuard`]) est partagé par le fichier et chaque source, jamais par
//! le fil d'indexation (qui s'arrête alors sur `Store(Discarded)`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use ma_es::SyntaxLevel;
use ma_io::{BlockCache, CacheConfig, IoError, IoStats, ReadAt, Source, SourceHealth};
use ma_store::Store;

use crate::index::{IndexError, IndexHandle, IndexOptions, OwnedSink, TsIndex, spawn_index_then};
use crate::observe::PacketObserver;
use crate::packet::PacketFormat;
use crate::scan::OpenError;
use crate::source::TsAuSource;
use crate::tables::StreamKind;

/// Lecture directe de la source du cache par l'indexeur (voir la documentation de
/// [`crate::source`]), comptée.
pub(crate) struct Direct {
    io: Arc<BlockCache<Source>>,
    syscalls: AtomicU64,
    bytes: AtomicU64,
}

impl Direct {
    fn counted(&self, read: Result<usize, IoError>) -> Result<usize, IoError> {
        self.syscalls.fetch_add(1, Ordering::Relaxed);
        self.bytes
            .fetch_add(read.as_ref().map_or(0, |n| *n as u64), Ordering::Relaxed);
        read
    }

    pub(crate) fn stats(&self) -> IoStats {
        IoStats {
            syscalls: self.syscalls.load(Ordering::Relaxed),
            bytes_read: self.bytes.load(Ordering::Relaxed),
            hits: 0,
        }
    }
}

impl ReadAt for Direct {
    fn len(&self) -> u64 {
        self.io.source().len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.counted(self.io.source().read_at(offset, buf))
    }

    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        self.counted(self.io.source().read_until(offset, buf, stop))
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        self.io.source().resume_after(failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        self.io.source().failed_segment_start(offset)
    }
}

/// PID vidéo indexés : ceux de la structure (programmes, puis ordre de la PMT), puis les autres
/// dans l'ordre de leur apparition.
fn candidates(index: &TsIndex) -> Vec<u16> {
    let videos = index.videos();
    let known = |pid: &u16| videos.iter().any(|v| v.0 == *pid);
    let mut out: Vec<u16> = index
        .structure()
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .filter(|s| s.analysed && matches!(s.kind, StreamKind::Video(Some(_))))
        .map(|s| s.pid)
        .filter(known)
        .collect();
    for (pid, _) in videos {
        if !out.contains(&pid) {
            out.push(pid);
        }
    }
    out
}

pub(crate) fn published(index: &TsIndex, pid: u16) -> u32 {
    index
        .with_video(pid, crate::VideoIndex::published)
        .unwrap_or(0)
}

/// STRUCT.TREE.06 : 1re vidéo (ordre de [`candidates`]) qui a des images, sinon la 1re tout court.
fn select(index: &TsIndex) -> Option<u16> {
    let all = candidates(index);
    all.iter()
        .copied()
        .find(|&pid| published(index, pid) > 0)
        .or_else(|| all.first().copied())
}

/// Erreur d'indexation des ouvertures de `TsAuSource` (`open*`), qui n'annulent jamais leur
/// indexation avant d'avoir rendu la source : `Cancelled` n'y arrive pas. Les lecteurs de
/// `ma-open` ont leur propre et seule traduction (`Cancelled` ⇒ `Abandoned`).
fn open_error(e: IndexError) -> OpenError {
    match e {
        IndexError::Io(e) => OpenError::Io(e),
        IndexError::Cancelled => OpenError::Io(IoError::Os(std::io::ErrorKind::Interrupted.into())),
        IndexError::Store(e) => OpenError::Store(e),
    }
}

/// Contrôle de fin de l'indexation : la source n'a pas changé depuis l'ouverture (`Modified`
/// retenu dans l'état partagé `health`, que toutes les sources voient), et n'est pas plus courte
/// que la longueur indexée `len` (`Truncated`).
fn check_end(health: &SourceHealth, src: &Source, len: u64) -> Result<(), IoError> {
    health.revalidate(src)?;
    health.gate(len)
}

/// Jeton de la base d'un fichier : partagé par le [`TsFile`] et ses sources ; le dernier qui le
/// lâche supprime la base si elle a été créée en interne (`owned`).
pub(crate) struct BaseGuard {
    store: Arc<Store>,
    owned: bool,
}

impl Drop for BaseGuard {
    fn drop(&mut self) {
        if self.owned {
            self.store.discard();
        }
    }
}

/// Jeton faible gardé par l'index : toute source construite sur cet index prend le jeton tant
/// qu'il vit.
pub(crate) type WeakGuard = Mutex<Weak<BaseGuard>>;

/// Fichier TS en cours d'indexation sur sa base de travail (voir la documentation du module).
pub struct TsFile {
    index: Arc<TsIndex>,
    io: Arc<BlockCache<Source>>,
    /// État de la source (modifiée, tronquée), partagé par toutes ses sources d'AU et le
    /// contrôle de fin de l'indexation.
    health: Arc<SourceHealth>,
    direct: Arc<Direct>,
    cancel: Arc<AtomicBool>,
    /// Jeton de la base (voir la documentation du module).
    guard: Arc<BaseGuard>,
    /// `None` une fois rendu par [`TsFile::into_parts`].
    handle: Mutex<Option<IndexHandle>>,
}

/// Ce qu'il faut pour ouvrir plus tard les sources d'AU d'un [`TsFile`] ([`TsFile::sources`]), sans
/// le tenir : ne garde ni l'indexeur, ni la base ; une source ouverte, elle, garde la base.
#[derive(Clone)]
pub struct TsSources {
    index: Arc<TsIndex>,
    io: Arc<BlockCache<Source>>,
    health: Arc<SourceHealth>,
}

impl TsSources {
    #[must_use]
    pub fn index(&self) -> &Arc<TsIndex> {
        &self.index
    }

    /// Voir [`TsFile::source`].
    #[must_use]
    pub fn source(&self, pid: u16) -> Option<TsAuSource> {
        TsAuSource::build(
            Arc::clone(&self.index),
            Arc::clone(&self.io),
            Arc::clone(&self.health),
            pid,
            None,
        )
    }
}

impl TsFile {
    /// Lance l'indexation en fond de `file` (format et 1er paquet donnés par
    /// [`crate::probe`]) dans `store` ; les messages de l'indexation vont dans
    /// `store.message_sink()`, validés avant que l'index soit publié complet. Comme
    /// `TsAuSource::open`, l'identité du fichier est contrôlée à la fin (`Io(Modified)` au
    /// `join`, index jamais `complete`).
    ///
    /// `store` appartient à l'appelant : jamais supprimée par le fichier, sauf par
    /// [`TsFile::abandon`].
    ///
    /// Syntaxe vidéo au niveau par défaut, `SyntaxLevel::IndexOnly` (aucune analyse `Syntax`),
    /// comme le registre de `ma-open`. Le niveau se choisit par [`TsFile::start_with_syntax`].
    #[must_use]
    pub fn start(file: Source, format: PacketFormat, start: u64, store: Arc<Store>) -> TsFile {
        Self::start_observed(file, format, start, store, Vec::new())
    }

    /// Comme [`TsFile::start`], avec des observateurs branchés dans la passe d'indexation (voir
    /// [`crate::PacketObserver`]) : une seule lecture du fichier pour l'index et les analyses.
    /// Syntaxe vidéo au niveau par défaut, `SyntaxLevel::IndexOnly`.
    #[must_use]
    pub fn start_observed(
        file: Source,
        format: PacketFormat,
        start: u64,
        store: Arc<Store>,
        observers: Vec<Box<dyn PacketObserver>>,
    ) -> TsFile {
        Self::start_with_syntax(
            file,
            format,
            start,
            store,
            observers,
            SyntaxLevel::default(),
        )
    }

    /// Comme [`TsFile::start_observed`], au niveau de syntaxe `syntax`. En `SyntaxLevel::Full`,
    /// une analyse `RunKind::Syntax` est ouverte ici et reçoit les messages de syntaxe (F8),
    /// close à la fin de l'indexation ; en `IndexOnly`, aucune. Les jeux de paramètres vont dans
    /// la table `param_sets` dans les deux cas.
    #[must_use]
    pub fn start_with_syntax(
        file: Source,
        format: PacketFormat,
        start: u64,
        store: Arc<Store>,
        observers: Vec<Box<dyn PacketObserver>>,
        syntax: SyntaxLevel,
    ) -> TsFile {
        Self::start_with_options(
            file,
            format,
            start,
            store,
            observers,
            IndexOptions {
                syntax,
                ..IndexOptions::default()
            },
        )
    }

    /// Comme `start_with_syntax`, avec les options d'index complètes (discontinuités, syntaxe).
    /// Les autres constructeurs l'appellent. Une lecture en échec de `file` (`IoError::Net`) est
    /// reprise là où la source l'indique ([`Source::resume_after`], qui y déclare une
    /// discontinuité), après les octets sains de la lecture.
    #[must_use]
    pub fn start_with_options(
        file: Source,
        format: PacketFormat,
        start: u64,
        store: Arc<Store>,
        observers: Vec<Box<dyn PacketObserver>>,
        opts: IndexOptions,
    ) -> TsFile {
        Self::start_with(file, format, start, store, false, observers, opts)
    }

    /// Comme [`TsFile::start`] sur une base créée en interne : supprimée avec le fichier et sa
    /// dernière source.
    pub(crate) fn start_owned(
        file: Source,
        format: PacketFormat,
        start: u64,
        store: Arc<Store>,
    ) -> TsFile {
        Self::start_with(
            file,
            format,
            start,
            store,
            true,
            Vec::new(),
            IndexOptions::default(),
        )
    }

    fn start_with(
        file: Source,
        format: PacketFormat,
        start: u64,
        store: Arc<Store>,
        owned: bool,
        observers: Vec<Box<dyn PacketObserver>>,
        opts: IndexOptions,
    ) -> TsFile {
        let syntax = opts.syntax;
        let cfg = CacheConfig::for_locality(file.locality());
        let len = file.len();
        let io = Arc::new(BlockCache::new(file, cfg));
        let direct = Arc::new(Direct {
            io: Arc::clone(&io),
            syscalls: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        });
        // Analyse `Syntax` refusée : l'indexation échoue sur cette erreur (rendue par `join`).
        let sink = OwnedSink::for_store(&store, syntax, len)
            .unwrap_or_else(|e| OwnedSink::Refused(Some(e)));
        let guard = Arc::new(BaseGuard {
            store: Arc::clone(&store),
            owned,
        });
        let index = Arc::new(TsIndex::new(format, len, store));
        index.set_guard(&guard);
        let health = Arc::new(SourceHealth::new());
        let (check, checked) = (Arc::clone(&io), Arc::clone(&health));
        let handle = spawn_index_then(
            Arc::clone(&direct) as Arc<dyn ReadAt>,
            start,
            Arc::clone(&index),
            opts,
            sink,
            Box::new(move || check_end(&checked, check.source(), len)),
            observers,
        );
        TsFile {
            index,
            io,
            health,
            direct,
            cancel: handle.cancel_flag(),
            guard,
            handle: Mutex::new(Some(handle)),
        }
    }

    #[must_use]
    pub fn index(&self) -> &Arc<TsIndex> {
        &self.index
    }

    /// Lecture directe du fichier (lectures comptées comme celles de l'indexeur), hors du cache
    /// de navigation : source de la passe d'observation (réanalyse).
    #[must_use]
    pub fn reader(&self) -> Arc<dyn ReadAt> {
        Arc::clone(&self.direct) as Arc<dyn ReadAt>
    }

    /// Cache de blocs de la navigation.
    #[must_use]
    pub fn io(&self) -> &Arc<BlockCache<Source>> {
        &self.io
    }

    /// Source d'AU du PID vidéo `pid` (lectures de l'indexeur comptées) ; `None` si `pid` n'est
    /// pas (encore) une vidéo de l'index. Les sources d'un même fichier partagent son cache de
    /// blocs et l'état constaté du fichier (modifié, tronqué).
    #[must_use]
    pub fn source(&self, pid: u16) -> Option<TsAuSource> {
        TsAuSource::build(
            Arc::clone(&self.index),
            Arc::clone(&self.io),
            Arc::clone(&self.health),
            pid,
            Some(Arc::clone(&self.direct)),
        )
    }

    /// De quoi ouvrir les sources du fichier depuis un autre fil.
    #[must_use]
    pub fn sources(&self) -> TsSources {
        TsSources {
            index: Arc::clone(&self.index),
            io: Arc::clone(&self.io),
            health: Arc::clone(&self.health),
        }
    }

    fn with_handle<R>(&self, f: impl FnOnce(&mut IndexHandle) -> R) -> Option<R> {
        self.handle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .map(f)
    }

    /// Erreur de l'indexation si son fil est fini (copie : `join` la rend aussi).
    fn failure(&self) -> Option<IndexError> {
        self.with_handle(IndexHandle::settle).flatten()
    }

    /// Attend, au plus `timeout`, la vidéo à montrer (règle de `open_progressive` de M2a) : la
    /// 1re vidéo de la PMT dès qu'elle a une image publiée, ou à la fin de l'indexation la 1re
    /// qui en a (STRUCT.TREE.06) ; rend son PID. L'attente est réveillée par chaque publication
    /// de l'index et par la fin de la passe (aucun sondage).
    ///
    /// `Ok(None)` : pas de vidéo à montrer, délai écoulé, ou indexation finie complète sans
    /// image vidéo ([`TsFile::index_end`] les distingue : lu avant l'appel, une fin vue
    /// signifie qu'aucune image ne viendra).
    ///
    /// # Errors
    /// L'erreur de l'indexation si elle échoue avant (`Io`, `Store`, `Cancelled`), même après
    /// avoir publié des images (copie : `join` la rend aussi).
    pub fn wait_first_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError> {
        let index = &self.index;
        let first = || {
            candidates(index)
                .first()
                .copied()
                .filter(|&p| published(index, p) > 0)
        };
        index.wait_change(timeout, || !index.pass_ended() && first().is_none());
        // Lu dans cet ordre : une passe finie a déjà publié son état final.
        let ended = index.pass_ended();
        let complete = index.progress().complete;
        if ended && !complete {
            // La passe est finie : son fil rend aussitôt son issue (attente bornée à sa sortie).
            return match self.with_handle(IndexHandle::wait) {
                Some(Err(e)) => Err(e),
                Some(Ok(())) | None => Ok(None),
            };
        }
        if let Some(pid) = first() {
            return Ok(Some(u32::from(pid)));
        }
        Ok(if complete {
            select(index).map(u32::from)
        } else {
            None
        })
    }

    /// Fin de l'indexation, sans attendre : `None` tant que son fil tourne ; ensuite `Ok(())`
    /// ou son erreur (copie : `join` la rend aussi ; `Cancelled` après [`TsFile::cancel`]).
    #[must_use]
    pub fn index_end(&self) -> Option<Result<(), IndexError>> {
        if !self.is_finished() {
            return None;
        }
        Some(self.failure().map_or(Ok(()), Err))
    }

    /// Jeton d'annulation de l'indexation (celui de [`TsFile::cancel`]) : un observateur de la
    /// passe le lève pour l'arrêter (borne de l'espace de travail, `ma-open`).
    #[must_use]
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// Demande l'arrêt de l'indexation (au bloc suivant) ; l'index partiel reste valable.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Vrai si le fil d'indexation est terminé : `join` ne bloque plus.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.with_handle(|h| h.is_finished()).unwrap_or(true)
    }

    /// Attend la fin de l'indexation (seule attente explicite du fil).
    ///
    /// # Errors
    /// Celle de l'indexation (`Io`, `Cancelled`, `Store`).
    pub fn join(&mut self) -> Result<(), IndexError> {
        match self
            .handle
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
        {
            Some(h) => h.wait(),
            None => Ok(()),
        }
    }

    /// Abandon explicite : annule l'indexation sans l'attendre et supprime la base tout de suite
    /// (même fournie par l'appelant), ce qui réveille aussi un indexeur bloqué sur la file.
    pub fn abandon(self) {
        self.guard.store.discard();
    }

    /// Source du PID `pid` et handle de l'indexation (M2a : `open_progressive`) ; le fichier
    /// n'est pas abandonné (la base vit avec la source).
    pub(crate) fn into_parts(self, pid: u16) -> Option<(TsAuSource, IndexHandle)> {
        let src = self.source(pid)?;
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        Some((src, handle))
    }

    /// Attente sans délai de la vidéo à montrer (`TsAuSource::open_progressive*`) : son PID, ou
    /// `NoVideo` si l'indexation finit sans image vidéo.
    pub(crate) fn wait_video(&self) -> Result<u16, OpenError> {
        let video = self.wait_first_frame(Duration::MAX).map_err(open_error)?;
        video
            .and_then(|v| u16::try_from(v).ok())
            .ok_or(OpenError::NoVideo)
    }

    /// Indexation complète, puis choix de la vidéo sur l'index complet (STRUCT.TREE.06, comme
    /// `open` de M2a) : la 1re vidéo des programmes qui a des images.
    pub(crate) fn finish(mut self) -> Result<TsAuSource, OpenError> {
        self.join().map_err(open_error)?;
        let pid = select(&self.index).ok_or(OpenError::NoVideo)?;
        self.source(pid).ok_or(OpenError::NoVideo)
    }
}

impl Drop for TsFile {
    fn drop(&mut self) {
        // Annule et lâche le fil (jamais attendu) ; le jeton de la base part avec le fichier.
        if let Some(mut handle) = self
            .handle
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            handle.detach();
        }
    }
}
