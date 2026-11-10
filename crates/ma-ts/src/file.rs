//! Fichier TS ouvert sur sa base de travail : cache de blocs partagé, index en construction
//! (fil `ma-index`), messages de l'indexation dans la base ([`Store::message_sink`]).
//!
//! [`TsFile`] est la brique commune des ouvertures (`TsAuSource::open*`, ouverture asynchrone de
//! `ma-open`) : une seule boucle d'attente de la 1re image ([`TsFile::wait_first_frame`]), une
//! seule séquence de démarrage ([`TsFile::start`]).
//!
//! # Abandon
//!
//! `Drop` annule l'indexation **sans attendre** son fil (C12). Si aucune source ne partage
//! l'index, la base est supprimée tout de suite (`Store::discard`), ce qui réveille aussi un
//! indexeur bloqué sur la file d'écriture ; sinon elle est supprimée quand son dernier détenteur
//! (source, fil d'indexation) la lâche.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ma_io::{BlockCache, CacheConfig, FileSource, IoError, IoStats, ReadAt};
use ma_store::Store;

use crate::index::{IndexError, IndexHandle, IndexOptions, OwnedSink, TsIndex, spawn_index_then};
use crate::packet::PacketFormat;
use crate::scan::OpenError;
use crate::source::TsAuSource;
use crate::tables::StreamKind;

/// Attente entre deux consultations de l'index pendant [`TsFile::wait_first_frame`].
const POLL: Duration = Duration::from_millis(1);
const CANCELLED: IoError = IoError::InvalidData("index-cancelled");

/// Lecture directe de la source du cache par l'indexeur (voir la documentation de
/// [`crate::source`]), comptée.
pub(crate) struct Direct {
    io: Arc<BlockCache<FileSource>>,
    syscalls: AtomicU64,
    bytes: AtomicU64,
}

impl Direct {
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
        self.syscalls.fetch_add(1, Ordering::Relaxed);
        let n = self.io.source().read_at(offset, buf)?;
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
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

pub(crate) fn index_error(e: IndexError) -> OpenError {
    match e {
        IndexError::Io(e) => OpenError::Io(e),
        IndexError::Cancelled => OpenError::Io(CANCELLED),
        IndexError::Store(e) => OpenError::Store(e),
    }
}

/// Fichier TS en cours d'indexation sur sa base de travail (voir la documentation du module).
pub struct TsFile {
    index: Arc<TsIndex>,
    io: Arc<BlockCache<FileSource>>,
    direct: Arc<Direct>,
    cancel: Arc<AtomicBool>,
    /// `None` une fois rendu par [`TsFile::into_parts`].
    handle: Mutex<Option<IndexHandle>>,
}

impl TsFile {
    /// Lance l'indexation en fond de `file` (format et 1er paquet donnés par
    /// [`crate::probe`]) dans `store` ; les messages de l'indexation vont dans
    /// `store.message_sink()`, validés avant que l'index soit publié complet. Comme
    /// `TsAuSource::open`, l'identité du fichier est contrôlée à la fin (`Io(Modified)` au
    /// `join`, index jamais `complete`).
    #[must_use]
    pub fn start(file: FileSource, format: PacketFormat, start: u64, store: Arc<Store>) -> TsFile {
        let cfg = CacheConfig::for_locality(file.locality());
        let len = file.len();
        let io = Arc::new(BlockCache::new(file, cfg));
        let direct = Arc::new(Direct {
            io: Arc::clone(&io),
            syscalls: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        });
        let sink = OwnedSink::Store(store.message_sink());
        let index = Arc::new(TsIndex::new(format, len, store));
        let check = Arc::clone(&io);
        let handle = spawn_index_then(
            Arc::clone(&direct) as Arc<dyn ReadAt>,
            start,
            Arc::clone(&index),
            IndexOptions::default(),
            sink,
            Box::new(move || check.source().check_unchanged()),
        );
        TsFile {
            index,
            io,
            direct,
            cancel: handle.cancel_flag(),
            handle: Mutex::new(Some(handle)),
        }
    }

    #[must_use]
    pub fn index(&self) -> &Arc<TsIndex> {
        &self.index
    }

    /// Cache de blocs de la navigation.
    #[must_use]
    pub fn io(&self) -> &Arc<BlockCache<FileSource>> {
        &self.io
    }

    /// Source d'AU du PID vidéo `pid` (lectures de l'indexeur comptées) ; `None` si `pid` n'est
    /// pas (encore) une vidéo de l'index.
    #[must_use]
    pub fn source(&self, pid: u16) -> Option<TsAuSource> {
        TsAuSource::build(
            Arc::clone(&self.index),
            Arc::clone(&self.io),
            pid,
            Some(Arc::clone(&self.direct)),
        )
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

    /// Attend la vidéo à montrer (règle de `open_progressive` de M2a) : la 1re vidéo de la PMT dès
    /// qu'elle a une image publiée, ou à la fin de l'indexation la 1re qui en a
    /// (STRUCT.TREE.06) ; rend son PID.
    ///
    /// # Errors
    /// L'erreur de l'indexation si elle échoue avant (`Io`, `Store`) ; `NoVideo` si elle se
    /// termine sans flux vidéo.
    pub fn wait_first_frame(&self) -> Result<u16, OpenError> {
        loop {
            // Fil fini sans index complet : l'indexation (ou le contrôle de fin) a échoué. Lu
            // dans cet ordre : un fil fini a déjà publié son état final.
            let finished = self.is_finished();
            let complete = self.index.progress().complete;
            if finished && !complete {
                return Err(self.failure().map_or(OpenError::NoVideo, index_error));
            }
            let first = candidates(&self.index).first().copied();
            if let Some(pid) = first.filter(|&p| published(&self.index, p) > 0) {
                return Ok(pid);
            }
            if complete || finished {
                if let Some(pid) = select(&self.index) {
                    return Ok(pid);
                }
                return Err(self.failure().map_or(OpenError::NoVideo, index_error));
            }
            std::thread::sleep(POLL);
        }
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
}

impl Drop for TsFile {
    fn drop(&mut self) {
        let Some(mut handle) = self
            .handle
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        // Détenteurs de l'index lus avant l'état du fil : une erreur ne peut que garder la base
        // (supprimée alors à la sortie du fil), jamais la supprimer sous une source.
        let holders = Arc::strong_count(&self.index);
        let running = !handle.is_finished();
        handle.detach();
        if holders <= 1 + usize::from(running) {
            self.index.store().discard();
        }
    }
}
