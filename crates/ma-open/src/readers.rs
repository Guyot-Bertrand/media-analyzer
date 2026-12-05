//! Lecteurs du MVP : TS ([`TsReader`], sur `ma_ts::TsFile`) et ES bruts ([`EsReader`], sur
//! [`EsFile`]), et leurs [`MediaFile`].
//!
//! La base reçue par `open` appartient au média : [`MediaFile::close`] annule l'indexation (et
//! l'analyse de transport d'un TS) sans l'attendre et la supprime ; sinon elle disparaît avec la dernière référence à la base
//! (`Drop` de `Store`), le média et ses sources lâchés.
//!
//! Les lecteurs du MVP ne lisent que [`Source::File`] (positions de l'index, cache de blocs) ;
//! une autre variante de [`Source`] (M8) rend `Unrecognized`. Généraliser `TsFile` et `EsFile` à
//! d'autres sources reste à faire en M8 (05, « Reports de M2b »).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{Alignment, AuSource, Progress, PtsOrder};
use ma_es::SyntaxLevel;
use ma_es::detect_es;
use ma_io::{FileSource, ReadAt, Source};
use ma_store::Store;
use ma_tr101290::{AnalysisOptions, Launch, TransportAnalysis};
use ma_ts::{IndexError, TsFile, detect_format};

use crate::check::SyntaxAnalysis;

use crate::es_file::{ES_PTS_STEP, ES_TRACK, EsFile};
use crate::registry::{
    AlignError, DEFAULT_SYNTAX_LAUNCH, FormatKind, FormatReader, Input, MediaFile, OpenError,
    VideoTrack,
};
use crate::syntax::SyntaxAccess;

/// Fichier local d'une entrée ; une autre variante de [`Source`] n'est pas lisible par les
/// lecteurs du MVP.
fn local_file(source: Source) -> Result<FileSource, OpenError> {
    match source {
        Source::File(f) => Ok(f),
        // `Source` est `#[non_exhaustive]` : variantes de M8.
        _ => Err(OpenError::Unrecognized),
    }
}

/// Issue d'une attente : un média fermé pendant l'attente rend `Abandoned`, quel que soit le
/// résultat (course entre `close` et `wait_first_frame`).
fn after_wait<T>(closed: &AtomicBool, r: Result<T, OpenError>) -> Result<T, OpenError> {
    if closed.load(Ordering::SeqCst) {
        Err(OpenError::Abandoned)
    } else {
        r
    }
}

/// Niveau de syntaxe de l'indexation pour le lancement `launch` du contrôle.
fn syntax_level(launch: Launch) -> SyntaxLevel {
    match launch {
        Launch::WithIndex => SyntaxLevel::Full,
        Launch::OnDemand => SyntaxLevel::IndexOnly,
    }
}

/// Erreur d'indexation vue par l'ouverture (`Cancelled` : seule `close` annule).
fn index_error(e: IndexError) -> OpenError {
    match e {
        IndexError::Io(e) => OpenError::Io(e),
        IndexError::Cancelled => OpenError::Abandoned,
        IndexError::Store(e) => e.into(),
    }
}

// ------------------------------------------------------------------ TS

/// Lecteur des flux de transport MPEG-2 (paquets de 188, 192, 204 et 208 octets). L'ouverture
/// prépare l'analyse de transport selon `analysis` (greffons lancés avec l'indexation ou à la
/// demande) et le contrôle de syntaxe vidéo selon `syntax` ; `Default` :
/// `AnalysisOptions::default()`, [`DEFAULT_SYNTAX_LAUNCH`].
#[derive(Debug, Clone)]
pub struct TsReader {
    pub analysis: AnalysisOptions,
    pub syntax: Launch,
}

impl Default for TsReader {
    fn default() -> TsReader {
        TsReader {
            analysis: AnalysisOptions::default(),
            syntax: DEFAULT_SYNTAX_LAUNCH,
        }
    }
}

impl FormatReader for TsReader {
    fn name(&self) -> &'static str {
        "ts"
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        detect_format(head).map(|(format, start)| FormatKind::Ts {
            format,
            start: start as u64,
        })
    }

    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let FormatKind::Ts { format, start } = kind else {
            return Err(OpenError::Unrecognized);
        };
        let file = local_file(input.source)?;
        // Greffons « avec l'indexation » sur la passe d'indexation (une seule lecture) ; les
        // réanalyses lisent par le lecteur direct du fichier, jamais par le cache de navigation.
        let (transport, observers) = TransportAnalysis::prepare(
            Arc::clone(&store),
            format,
            start,
            file.len(),
            self.analysis.clone(),
        )?;
        let file = TsFile::start_with_syntax(
            file,
            format,
            start,
            store,
            observers,
            syntax_level(self.syntax),
        );
        transport.attach(Arc::clone(file.index()), file.reader());
        let syntax = Arc::new(SyntaxAnalysis::ts(
            self.syntax,
            Arc::clone(file.index()),
            file.reader(),
            Arc::clone(file.index().store()),
        ));
        Ok(Box::new(TsMedia {
            file,
            kind,
            transport,
            syntax,
            closed: AtomicBool::new(false),
        }))
    }
}

/// Fichier TS ouvert (voir la documentation du module).
struct TsMedia {
    file: TsFile,
    kind: FormatKind,
    transport: Arc<TransportAnalysis>,
    syntax: Arc<SyntaxAnalysis>,
    closed: AtomicBool,
}

impl TsMedia {
    fn error(e: ma_ts::OpenError) -> OpenError {
        match e {
            ma_ts::OpenError::Empty => OpenError::Empty,
            ma_ts::OpenError::AccessDenied => OpenError::AccessDenied,
            ma_ts::OpenError::NotTs => OpenError::Unrecognized,
            ma_ts::OpenError::NoVideo => OpenError::NoVideo,
            ma_ts::OpenError::Io(e) => OpenError::Io(e),
            ma_ts::OpenError::Store(e) => e.into(),
        }
    }
}

impl MediaFile for TsMedia {
    fn format(&self) -> FormatKind {
        self.kind
    }

    fn videos(&self) -> Vec<VideoTrack> {
        let index = self.file.index();
        let structure = index.structure();
        index
            .videos()
            .into_iter()
            .map(|(pid, codec)| VideoTrack {
                id: u32::from(pid),
                codec,
                program: structure
                    .programs
                    .iter()
                    .find(|p| p.streams.iter().any(|s| s.pid == pid))
                    .map(|p| p.number),
            })
            .collect()
    }

    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.file
            .source(u16::try_from(video).ok()?)
            .map(|s| Arc::new(s) as Arc<dyn AuSource>)
    }

    fn progress(&self) -> Progress {
        self.file.index().progress()
    }

    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let r = after_wait(&self.closed, Ok(()))
            .and_then(|()| self.file.wait_first_frame().map_err(Self::error));
        after_wait(&self.closed, r.map(u32::from))
    }

    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        let pid = u16::try_from(video).map_err(|_| AlignError::UnknownVideo)?;
        Ok(self.file.index().aligned(pid, pres_idx)?)
    }

    fn store(&self) -> &Arc<Store> {
        self.file.index().store()
    }

    /// Annule l'indexation et le contrôle de syntaxe, supprime la base, puis arrête l'analyse
    /// de transport (ses fils s'arrêtent au bloc suivant ; base supprimée, rien n'est plus
    /// écrit).
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.file.cancel();
        self.syntax.cancel();
        self.store().discard();
        self.transport.cancel();
    }

    fn transport(&self) -> Option<Arc<TransportAnalysis>> {
        Some(Arc::clone(&self.transport))
    }

    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let source = self.file.source(u16::try_from(video).ok()?)?;
        Some(Arc::new(SyntaxAccess::ts(source, Arc::clone(self.store()))))
    }

    fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> {
        Some(Arc::clone(&self.syntax))
    }
}

// ------------------------------------------------------------------ ES bruts

/// Lecteur des flux élémentaires vidéo bruts (H.264, HEVC, MPEG-2, STRUCT.OPEN.03). Une tête
/// qui est celle d'un TS n'en est jamais un, même si ce lecteur est essayé avant [`TsReader`] :
/// la règle de synchronisation TS (`ma_ts::detect_format`, seule du moteur, sur toute la tête)
/// est appliquée avant `ma_es::detect_es`. Le contrôle de syntaxe vidéo est lancé selon
/// `syntax` ; `Default` : [`DEFAULT_SYNTAX_LAUNCH`].
#[derive(Debug, Clone, Copy)]
pub struct EsReader {
    pub syntax: Launch,
}

impl Default for EsReader {
    fn default() -> EsReader {
        EsReader {
            syntax: DEFAULT_SYNTAX_LAUNCH,
        }
    }
}

impl FormatReader for EsReader {
    fn name(&self) -> &'static str {
        "raw-es"
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        if detect_format(head).is_some() {
            return None;
        }
        detect_es(head).map(FormatKind::RawEs)
    }

    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let FormatKind::RawEs(codec) = kind else {
            return Err(OpenError::Unrecognized);
        };
        let file = local_file(input.source)?;
        let file = EsFile::start_with_syntax(file, codec, store, syntax_level(self.syntax));
        Ok(Box::new(EsMedia::new(file, self.syntax)))
    }
}

/// ES brut ouvert : une piste vidéo, [`ES_TRACK`], sans programme ni autre piste.
struct EsMedia {
    file: EsFile,
    syntax: Arc<SyntaxAnalysis>,
    closed: AtomicBool,
}

impl EsMedia {
    fn new(file: EsFile, launch: Launch) -> EsMedia {
        let syntax = Arc::new(SyntaxAnalysis::es(
            launch,
            Arc::clone(file.index()),
            Arc::clone(file.io()),
            Arc::clone(file.store()),
        ));
        EsMedia {
            file,
            syntax,
            closed: AtomicBool::new(false),
        }
    }
}

impl MediaFile for EsMedia {
    fn format(&self) -> FormatKind {
        FormatKind::RawEs(self.file.codec())
    }

    fn videos(&self) -> Vec<VideoTrack> {
        vec![VideoTrack {
            id: u32::from(ES_TRACK),
            codec: self.file.codec(),
            program: None,
        }]
    }

    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        (video == u32::from(ES_TRACK)).then(|| Arc::new(self.file.source()) as Arc<dyn AuSource>)
    }

    fn progress(&self) -> Progress {
        self.file.progress()
    }

    /// `Ok(0)` d'[`EsFile::wait_first_frame`] (indexation complète sans image) ⇒ `NoVideo`.
    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let r =
            after_wait(&self.closed, Ok(())).and_then(|()| match self.file.wait_first_frame() {
                Ok(0) => Err(OpenError::NoVideo),
                Ok(_) => Ok(u32::from(ES_TRACK)),
                Err(e) => Err(index_error(e)),
            });
        after_wait(&self.closed, r)
    }

    /// Aucune autre piste : `tracks` est vide. `order` vaut `PtsOrder::Decode` : `time` est la
    /// clé interne de l'image (`decode_idx × ES_PTS_STEP`, jamais un horodatage : spec M2b §10.2,
    /// C25) et `duration` son pas.
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        if video != u32::from(ES_TRACK) {
            return Err(AlignError::UnknownVideo);
        }
        let index = self.file.index();
        let decode_idx = index
            .decode_idx_of(pres_idx)
            .ok_or(AlignError::NotPublished)?;
        let entry = index.entry(decode_idx).ok_or(AlignError::NotPublished)?;
        let au = index.au(decode_idx)?.ok_or(AlignError::NotPublished)?;
        Ok(Alignment {
            video_pid: ES_TRACK,
            pres_idx,
            order: PtsOrder::Decode,
            time: entry.pts,
            duration: ES_PTS_STEP,
            captions: au.captions,
            tracks: Vec::new(),
        })
    }

    fn store(&self) -> &Arc<Store> {
        self.file.store()
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.file.cancel();
        self.syntax.cancel();
        self.file.store().discard();
    }

    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        (video == u32::from(ES_TRACK)).then(|| Arc::new(self.file.syntax()))
    }

    fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> {
        Some(Arc::clone(&self.syntax))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::Codec;
    use ma_io::IoError;
    use ma_store::StoreError;

    #[test]
    fn close_during_a_wait_wins_over_its_result() {
        // `close` arrivé pendant l'attente : `Abandoned`, que l'attente ait réussi ou échoué.
        let closed = AtomicBool::new(false);
        assert!(matches!(after_wait(&closed, Ok(7u32)), Ok(7)));
        assert!(matches!(
            after_wait::<u32>(&closed, Err(OpenError::NoVideo)),
            Err(OpenError::NoVideo)
        ));
        closed.store(true, Ordering::SeqCst);
        assert!(matches!(
            after_wait(&closed, Ok(7u32)),
            Err(OpenError::Abandoned)
        ));
        assert!(matches!(
            after_wait::<u32>(&closed, Err(OpenError::Io(IoError::Modified))),
            Err(OpenError::Abandoned)
        ));
    }

    #[test]
    fn align_errors_of_ts_map_to_registry_errors() {
        use ma_ts::AlignError as Ts;
        assert!(matches!(
            AlignError::from(Ts::UnknownVideo),
            AlignError::UnknownVideo
        ));
        assert!(matches!(
            AlignError::from(Ts::NotPublished),
            AlignError::NotPublished
        ));
        assert!(matches!(
            AlignError::from(Ts::NotReferenceVideo),
            AlignError::NotReferenceVideo
        ));
        assert!(matches!(
            AlignError::from(Ts::Store(StoreError::Discarded)),
            AlignError::Store(StoreError::Discarded)
        ));
    }

    #[test]
    fn index_errors_map_to_open_errors() {
        assert!(matches!(
            index_error(IndexError::Cancelled),
            OpenError::Abandoned
        ));
        assert!(matches!(
            index_error(IndexError::Store(StoreError::Discarded)),
            OpenError::Abandoned
        ));
        assert!(matches!(
            index_error(IndexError::Store(StoreError::WriterStopped)),
            OpenError::Workspace(StoreError::WriterStopped)
        ));
        assert!(matches!(
            index_error(IndexError::Io(IoError::Modified)),
            OpenError::Io(IoError::Modified)
        ));
    }

    /// Indexation complète sans aucune image (`EsFile::wait_first_frame` ⇒ `Ok(0)`) : `NoVideo`.
    /// Le registre n'y mène pas en pratique (une tête reconnue porte au moins une AU, même faite
    /// de seuls jeux de paramètres) : l'adaptateur est vérifié sur un index vide.
    #[test]
    fn raw_es_without_pictures_is_no_video() {
        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vide.h264");
        std::fs::write(&path, [0xFFu8; 4096]).unwrap();
        let media = EsMedia::new(
            EsFile::start(
                ma_io::FileSource::open(&path).unwrap(),
                Codec::H264,
                ws.create_store(ma_store::StoreOptions::default()).unwrap(),
            ),
            Launch::WithIndex,
        );
        assert!(matches!(media.wait_first_frame(), Err(OpenError::NoVideo)));
        assert!(matches!(
            media.alignment(u32::from(ES_TRACK), 0),
            Err(AlignError::NotPublished)
        ));
        media.close();
        assert!(media.store().is_discarded());
    }

    /// Source en mémoire bridée (`latency` par lecture), lectures comptées.
    struct Slow {
        data: Vec<u8>,
        latency: std::time::Duration,
        reads: std::sync::atomic::AtomicU64,
    }

    impl ReadAt for Slow {
        fn len(&self) -> u64 {
            self.data.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.latency);
            let from = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(self.data.len());
            let n = buf.len().min(self.data.len() - from);
            buf[..n].copy_from_slice(&self.data[from..from + n]);
            Ok(n)
        }
    }

    /// `close` arrête une réanalyse en cours de lecture : le fil s'arrête au bloc en lecture
    /// (une passe complète de `ts_tr` lit 3 blocs de 4 Mio).
    #[test]
    fn close_stops_a_running_reanalysis() {
        use ma_store::RunKind;
        use ma_tr101290::TrConfig;
        use std::time::{Duration, Instant};

        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let path = ma_testkit::corpus_file("ts_tr");
        let (file, format, start) = ma_ts::probe(&path).unwrap();
        let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
        let opts = AnalysisOptions {
            tr: Launch::OnDemand,
            bitrate: Launch::OnDemand,
            ..AnalysisOptions::default()
        };
        let (transport, observers) =
            TransportAnalysis::prepare(Arc::clone(&store), format, start, file.len(), opts)
                .unwrap();
        let mut ts = TsFile::start_observed(file, format, start, store, observers);
        ts.join().unwrap();
        let slow = Arc::new(Slow {
            data: std::fs::read(&path).unwrap(),
            latency: Duration::from_millis(300),
            reads: std::sync::atomic::AtomicU64::new(0),
        });
        transport.attach(Arc::clone(ts.index()), Arc::clone(&slow) as Arc<dyn ReadAt>);
        let syntax = Arc::new(SyntaxAnalysis::ts(
            Launch::OnDemand,
            Arc::clone(ts.index()),
            ts.reader(),
            Arc::clone(ts.index().store()),
        ));
        let media = TsMedia {
            file: ts,
            kind: FormatKind::Ts { format, start },
            transport: Arc::clone(&transport),
            syntax,
            closed: AtomicBool::new(false),
        };
        transport
            .analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
            .unwrap();
        // Premier bloc traité, deuxième en lecture.
        let t0 = Instant::now();
        while slow.reads.load(Ordering::SeqCst) < 2 {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "la réanalyse ne lit pas"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        media.close();
        assert!(media.store().is_discarded());
        assert!(
            transport.wait_idle(Duration::from_secs(10)),
            "réanalyse non arrêtée"
        );
        assert_eq!(slow.reads.load(Ordering::SeqCst), 2, "passe allée au bout");
        assert!(media.transport().is_some());
    }

    #[test]
    fn readers_refuse_a_kind_that_is_not_theirs() {
        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.bin");
        std::fs::write(&path, [1u8; 16]).unwrap();
        let input = || {
            Input::open(
                crate::Location::File(path.clone()),
                Arc::new(crate::FsResolver),
            )
            .unwrap()
        };
        let store = || ws.create_store(ma_store::StoreOptions::default()).unwrap();
        assert!(matches!(
            TsReader::default().open(input(), FormatKind::RawEs(Codec::H264), store()),
            Err(OpenError::Unrecognized)
        ));
        assert!(matches!(
            EsReader::default().open(input(), FormatKind::Other("x"), store()),
            Err(OpenError::Unrecognized)
        ));
    }
}
