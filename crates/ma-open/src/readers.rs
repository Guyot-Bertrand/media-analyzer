//! Lecteurs du MVP : TS ([`TsReader`], sur `ma_ts::TsFile`) et ES bruts ([`EsReader`], sur
//! [`EsFile`]), et leurs [`MediaFile`].
//!
//! La base reçue par `open` appartient au média : [`MediaFile::close`] annule le contrôle de
//! syntaxe, l'analyse de transport d'un TS, puis l'indexation, sans rien attendre, et la
//! supprime ; sinon elle disparaît avec la dernière référence à la base (`Drop` de `Store`), le
//! média et ses sources lâchés.
//!
//! Les passes de fond (réanalyse de transport, contrôle de syntaxe) lisent le fichier par le
//! lecteur direct, enveloppé par `background_reader` s'il est donné (barrière de `ma-engine`).
//!
//! Les lecteurs prennent la [`Source`] de l'[`Input`] telle quelle : fichier, ressource HTTP,
//! source segmentée (M8a). Le cache de blocs est réglé selon sa localité.
//!
//! Une seule traduction des erreurs d'indexation ([`index_error`]) sert aux deux lecteurs : une
//! annulation (`IndexError::Cancelled`, requête réseau annulée) est un abandon, jamais un échec.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ma_core::{
    Alignment, AuSource, Discontinuities, Family, Message, Param, Progress, PtsOrder, Severity,
};
use ma_es::SyntaxLevel;
use ma_es::detect_es;
use ma_io::{IoError, NetErrorKind, ReadAt, Source};
use ma_store::{ReadLane, RunStatus, Store, StoreError, Workspace};
use ma_tr101290::{AnalysisOptions, Launch, TransportAnalysis};
use ma_ts::{
    FrameLookup, IndexError, IndexOptions, PacketObserver, ScanEvent, TsFile, TsIndex, TsStructure,
    detect_format,
};

use crate::check::SyntaxAnalysis;
use crate::ott::{LostSegments, OttMedia, report};

use crate::buffers::BuffersAnalysis;
use crate::es_file::{ES_PTS_STEP, ES_TRACK, EsFile};
use crate::registry::{
    AlignError, BackgroundReader, DEFAULT_SYNTAX_LAUNCH, FormatKind, FormatReader, FrameAt,
    FrameInfo, Input, MediaFile, OpenError, VideoTrack, wrap_name,
};
use crate::syntax::SyntaxAccess;
use crate::timing::TimingAnalysis;

/// Nom du lecteur TS ([`FormatReader::name`]).
pub(crate) const TS_READER: &str = "ts";
/// Nom du lecteur des ES bruts ([`FormatReader::name`]).
pub(crate) const RAW_ES_READER: &str = "raw-es";

/// Lecteur des passes de fond : `direct`, enveloppé par `wrap` s'il est donné.
pub(crate) fn background(
    wrap: Option<&BackgroundReader>,
    direct: Arc<dyn ReadAt>,
) -> Arc<dyn ReadAt> {
    match wrap {
        Some(w) => w(direct),
        None => direct,
    }
}

/// Tranche d'attente de la 1re image entre deux consultations de la fermeture du média
/// ([`first_frame`]) : borne le délai de rendu de `wait_first_frame` après `close`.
const CLOSE_CHECK: Duration = Duration::from_millis(100);

/// Attente de la 1re image commune aux deux lecteurs, sur `wait` (`TsFile` ou `EsFile` :
/// `Some(piste)`, ou `None` à l'échéance ou à la fin sans image) et `ended` (fin de la passe
/// d'indexation, lue **avant** chaque attente : vue, aucune image ne viendra plus ⇒ `NoVideo`).
/// Le média fermé pendant l'attente rend `Abandoned` au plus une tranche plus tard.
pub(crate) fn first_frame(
    closed: &AtomicBool,
    ended: impl Fn() -> bool,
    wait: impl Fn(Duration) -> Result<Option<u32>, IndexError>,
) -> Result<u32, OpenError> {
    loop {
        if closed.load(Ordering::SeqCst) {
            return Err(OpenError::Abandoned);
        }
        let over = ended();
        match wait(CLOSE_CHECK).map_err(index_error)? {
            Some(video) => return Ok(video),
            None if over => return Err(OpenError::NoVideo),
            None => {}
        }
    }
}

/// Issue d'une attente : un média fermé pendant l'attente rend `Abandoned`, quel que soit le
/// résultat (course entre `close` et `wait_first_frame`).
pub(crate) fn after_wait<T>(closed: &AtomicBool, r: Result<T, OpenError>) -> Result<T, OpenError> {
    if closed.load(Ordering::SeqCst) {
        Err(OpenError::Abandoned)
    } else {
        r
    }
}

/// Niveau de syntaxe de l'indexation pour le lancement `launch` du contrôle.
pub(crate) fn syntax_level(launch: Launch) -> SyntaxLevel {
    match launch {
        Launch::WithIndex => SyntaxLevel::Full,
        Launch::OnDemand => SyntaxLevel::IndexOnly,
    }
}

/// Erreur d'indexation vue par l'ouverture, seule traduction des lecteurs TS et ES : une
/// annulation (`Cancelled` : `close` ou `cancel_index` ; requête réseau annulée par la
/// fermeture) ⇒ `Abandoned` ; base supprimée ⇒ `Abandoned` (`From<StoreError>`).
pub(crate) fn index_error(e: IndexError) -> OpenError {
    match e {
        IndexError::Cancelled
        | IndexError::Io(IoError::Net {
            kind: NetErrorKind::Cancelled,
            ..
        }) => OpenError::Abandoned,
        IndexError::Io(e) => OpenError::Io(e),
        IndexError::Store(e) => e.into(),
    }
}

// ------------------------------------------------------------------ TS

/// Lecteur des flux de transport MPEG-2 (paquets de 188, 192, 204 et 208 octets). L'ouverture
/// prépare l'analyse de transport selon `analysis` (greffons lancés avec l'indexation ou à la
/// demande) et le contrôle de syntaxe vidéo selon `syntax` ; les passes de fond lisent par
/// `background_reader` (voir la documentation du module). `Default` :
/// `AnalysisOptions::default()`, [`DEFAULT_SYNTAX_LAUNCH`], aucune enveloppe.
#[derive(Clone)]
pub struct TsReader {
    pub analysis: AnalysisOptions,
    pub syntax: Launch,
    pub background_reader: Option<BackgroundReader>,
}

impl std::fmt::Debug for TsReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TsReader")
            .field("analysis", &self.analysis)
            .field("syntax", &self.syntax)
            .field(
                "background_reader",
                &wrap_name(self.background_reader.as_ref()),
            )
            .finish()
    }
}

impl Default for TsReader {
    fn default() -> TsReader {
        TsReader {
            analysis: AnalysisOptions::default(),
            syntax: DEFAULT_SYNTAX_LAUNCH,
            background_reader: None,
        }
    }
}

impl FormatReader for TsReader {
    fn name(&self) -> &'static str {
        TS_READER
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
        let extras = TsExtras {
            discontinuities: Discontinuities::empty(),
            soft_boundaries: Arc::from([]),
            workspace: input.workspace,
            ott: None,
            session: None,
            encrypted: false,
        };
        self.open_media(input.source, kind, store, extras)
    }
}

/// Ce qu'une ouverture de TS reçoit en plus de la source : discontinuités déclarées (source
/// segmentée), espace de travail dont la borne est surveillée, partie OTT, jeton de la session
/// (levé par `close`), tranches vidéo chiffrées (SAMPLE-AES : syntaxe et décodage refusés).
pub(crate) struct TsExtras {
    pub(crate) discontinuities: Arc<Discontinuities>,
    /// Limites qui touchent un segment reconstitué (index et analyse de transport).
    pub(crate) soft_boundaries: Arc<[u64]>,
    pub(crate) workspace: Option<Arc<Workspace>>,
    pub(crate) ott: Option<OttMedia>,
    pub(crate) session: Option<Arc<AtomicBool>>,
    pub(crate) encrypted: bool,
}

impl TsReader {
    /// Ouvre le TS `file` (format `kind`) sur `store` avec `extras` : la même liste de
    /// discontinuités va à l'indexation et à l'analyse de transport (partie OTT seulement ; un
    /// fichier garde celles de `analysis`), et la passe d'indexation est surveillée par
    /// [`IndexGuard`] (borne de l'espace de travail, segments perdus).
    pub(crate) fn open_media(
        &self,
        file: Source,
        kind: FormatKind,
        store: Arc<Store>,
        extras: TsExtras,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let FormatKind::Ts { format, start } = kind else {
            return Err(OpenError::Unrecognized);
        };
        let downloaded = matches!(file, Source::Http(_)) && !file.is_in_memory();
        let mut analysis = self.analysis.clone();
        if extras.ott.is_some() {
            analysis.discontinuities = Arc::clone(&extras.discontinuities);
            analysis.soft_boundaries = Arc::clone(&extras.soft_boundaries);
        }
        // Greffons « avec l'indexation » sur la passe d'indexation (une seule lecture) ; les
        // réanalyses lisent par le lecteur direct du fichier, jamais par le cache de navigation.
        let (transport, mut observers) =
            TransportAnalysis::prepare(Arc::clone(&store), format, start, file.len(), analysis)?;
        // Jeton de l'indexation créé ici : la garde le tient dès le premier point de contrôle.
        let stop = Arc::new(AtomicBool::new(false));
        let full = Arc::new(AtomicBool::new(false));
        let table = extras.ott.as_ref().and_then(|o| o.table.clone());
        if extras.workspace.is_some() || table.is_some() {
            observers.push(Box::new(IndexGuard {
                store: Arc::clone(&store),
                workspace: extras.workspace.clone(),
                lost: table.map(LostSegments::new),
                // Variante analysée : cohérence de ses événements à la fin de l'indexation.
                indexed: 0,
                coherence: extras
                    .ott
                    .clone()
                    .filter(|o| o.variant.is_some() && o.table.is_some()),
                stop: Arc::clone(&stop),
                full: Arc::clone(&full),
                next_entries: 1,
                next_bytes: CHECK_BYTES,
            }));
        }
        // SAMPLE-AES : tranches chiffrées, syntaxe lue au seul niveau de l'index, sans faute.
        let syntax = if extras.encrypted {
            SyntaxLevel::IndexOnly
        } else {
            syntax_level(self.syntax)
        };
        let file = TsFile::start_with_options(
            file,
            format,
            start,
            store,
            observers,
            IndexOptions {
                syntax,
                discontinuities: extras.discontinuities,
                soft_boundaries: extras.soft_boundaries,
                cancel: Some(stop),
                ..IndexOptions::default()
            },
        );
        let reader = background(self.background_reader.as_ref(), file.reader());
        transport.attach(Arc::clone(file.index()), Arc::clone(&reader));
        let syntax = Arc::new(SyntaxAnalysis::ts(
            self.syntax,
            file.sources(),
            Arc::clone(&reader),
            extras.ott.as_ref().and_then(|o| o.table.clone()),
        ));
        Ok(Box::new(TsMedia {
            file,
            kind,
            transport,
            timing: Arc::new(syntax.timing()),
            buffers: Arc::new(syntax.buffers()),
            syntax,
            background: reader,
            closed: AtomicBool::new(false),
            ott: extras.ott,
            session: extras.session,
            encrypted: extras.encrypted,
            downloaded,
            full,
        }))
    }
}

/// Garde de la passe d'indexation d'un TS, observateur des seuls points de contrôle et de la fin
/// de passe (sans les événements du scanner, donc sans horloge d'arrivée) :
///
/// - **borne de l'espace de travail** (`WORK.MAX.01`) : `Workspace::over_budget` au point de
///   contrôle où la première image est publiée, puis toutes les [`CHECK_ENTRIES`] images
///   publiées, et au plus tard tous les [`CHECK_BYTES`] octets lus depuis le contrôle précédent
///   (avec ou sans vidéo) ; vrai, l'indexation est arrêtée comme par une annulation (résultats
///   partiels gardés, consultables) avec le message `store-workspace-full`, et sa fin est
///   [`OpenError::WorkspaceFull`] ;
/// - **segments perdus** (`SEG.MISSING.01`) : à la fin de la passe, ou à son arrêt,
///   `ott-segment-lost` pour chaque segment absent de la table, et les messages de la table
///   (`store-cache-full`) ; ceux-ci aussi à chaque publication ;
/// - **cohérence des événements** (`SEG.EVENT.03`, variante d'un manifeste) : à la fin de la
///   passe, ou à son arrêt, sur le fil de l'index (`ott::coherence`).
struct IndexGuard {
    store: Arc<Store>,
    workspace: Option<Arc<Workspace>>,
    lost: Option<LostSegments>,
    /// Variante analysée (manifeste, variante et table) : contrôle de cohérence de ses
    /// événements à la fin de la passe.
    coherence: Option<OttMedia>,
    /// Position (octets virtuels) atteinte par l'indexation au dernier point de contrôle ou à
    /// la dernière publication : borne des segments examinés par la cohérence à l'arrêt.
    indexed: u64,
    /// Jeton d'annulation de l'indexation (celui de la passe, donné à son lancement).
    stop: Arc<AtomicBool>,
    /// Borne atteinte (message émis) : partagé avec le média, dont la fin d'indexation devient
    /// [`OpenError::WorkspaceFull`].
    full: Arc<AtomicBool>,
    /// Images publiées à partir desquelles la borne est de nouveau contrôlée.
    next_entries: u64,
    /// Octets lus à partir desquels la borne est de nouveau contrôlée.
    next_bytes: u64,
}

/// Images publiées entre deux contrôles de la borne de l'espace de travail ([`IndexGuard`]).
const CHECK_ENTRIES: u64 = 4_096;
/// Octets lus au plus entre deux contrôles de la borne, quel que soit le nombre d'images publiées
/// entre-temps (contenu sans vidéo, ou aux images rares).
const CHECK_BYTES: u64 = 256 << 20;

/// Images publiées de toutes les vidéos de l'index.
fn published_entries(index: &TsIndex) -> u64 {
    index
        .videos()
        .iter()
        .map(|&(pid, _)| {
            u64::from(
                index
                    .with_video(pid, ma_ts::VideoIndex::published)
                    .unwrap_or(0),
            )
        })
        .sum()
}

impl IndexGuard {
    fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn report_lost(&mut self) {
        if let Some(lost) = &mut self.lost {
            report(&self.store, lost.drain());
        }
    }

    /// Cohérence des événements de la variante (une fois, fin ou arrêt de la passe) ; une erreur
    /// de la base (base jetée, écrivain arrêté) n'a rien à signaler de plus.
    fn check_coherence(&mut self, indexed: u64) {
        if let Some(ott) = self.coherence.take() {
            let _ = crate::ott::coherence(&ott, &self.store, indexed);
        }
    }
}

impl PacketObserver for IndexGuard {
    fn event(&mut self, _: &ScanEvent<'_>, _: Option<i64>) {}

    fn wants_events(&self) -> bool {
        false
    }

    fn checkpoint(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.indexed = self.indexed.max(done);
        if self.full.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(ws) = &self.workspace else {
            return Ok(());
        };
        let entries = published_entries(index);
        if entries < self.next_entries && done < self.next_bytes {
            return Ok(());
        }
        self.next_entries = entries.max(1) + CHECK_ENTRIES;
        self.next_bytes = done.saturating_add(CHECK_BYTES);
        if ws.over_budget() {
            self.full.store(true, Ordering::Relaxed);
            let max = ws.max_bytes().unwrap_or(0) >> 20;
            let m = Message::new(&ma_store::WORKSPACE_FULL, Severity::Error, Family::File, "")
                .param("max", Param::UInt(max));
            report(&self.store, vec![m]);
            self.request_stop();
        }
        Ok(())
    }

    fn publish(&mut self, _index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.indexed = self.indexed.max(done);
        if let Some(lost) = &self.lost {
            report(&self.store, lost.table_messages());
        }
        Ok(())
    }

    fn finish(&mut self, _index: &TsIndex, _end: u64) -> Result<(), StoreError> {
        self.report_lost();
        // Passe allée au bout : toute la ressource est indexée.
        self.check_coherence(u64::MAX);
        Ok(())
    }

    fn abort(&mut self, _status: RunStatus) {
        self.report_lost();
        let indexed = self.indexed;
        self.check_coherence(indexed);
    }
}

/// Génération de la structure rendue par [`MediaFile::ts_structure`] : celle de l'index (une
/// republication par changement de structure, au plus une par paquet), modulo 2^32. Elle n'est
/// comparée qu'en égalité (le moteur y voit un changement) : au-delà de `u32::MAX`
/// republications (plus de 800 Go de TS dont chaque paquet changerait la structure,
/// inatteignable), elle repart de 0 au lieu de se figer ; un changement ne serait manqué que si
/// exactement 2^32 republications séparaient deux lectures.
fn structure_generation(generation: u64) -> u32 {
    u32::try_from(generation & u64::from(u32::MAX)).unwrap_or_default()
}

/// Fichier TS ouvert (voir la documentation du module).
struct TsMedia {
    file: TsFile,
    kind: FormatKind,
    transport: Arc<TransportAnalysis>,
    syntax: Arc<SyntaxAnalysis>,
    timing: Arc<TimingAnalysis>,
    buffers: Arc<BuffersAnalysis>,
    /// Lecteur des passes de fond (accès de fond à la syntaxe).
    background: Arc<dyn ReadAt>,
    closed: AtomicBool,
    /// Partie OTT (variante d'un manifeste).
    ott: Option<OttMedia>,
    /// Jeton de la session OTT, levé par `close` (requêtes en cours des segments).
    session: Option<Arc<AtomicBool>>,
    /// Tranches vidéo chiffrées (SAMPLE-AES) : syntaxe vidéo et décodage refusés — aucune
    /// source d'AU ([`MediaFile::source`] rend `None`), le moteur ne décode jamais une tranche
    /// chiffrée ; l'index (images, alignement, transport) reste.
    encrypted: bool,
    /// Fichier lu en HTTP simple ([`MediaFile::downloaded`]).
    downloaded: bool,
    /// Borne de l'espace de travail atteinte ([`IndexGuard`]) : l'arrêt de l'indexation est
    /// [`OpenError::WorkspaceFull`], pas un abandon.
    full: Arc<AtomicBool>,
}

impl TsMedia {
    /// Index complet (`Progress::complete`, posé avant la fin du fil et définitif) : toutes les
    /// images sont publiées, la dernière contient ce qui la suit. Passe d'indexation finie sans
    /// index complet (annulée ou en échec) : ce qui n'est pas situé ne le sera jamais (`None`,
    /// jamais `Pending`). La fin de la passe est lue avant `complete`, pour qu'un index fini
    /// entre les deux lectures soit vu complet.
    fn locate(
        &self,
        find: impl FnOnce(&TsIndex, bool) -> Result<FrameLookup, StoreError>,
    ) -> Result<FrameAt, StoreError> {
        let ended = self.file.index_end().is_some();
        let index = self.file.index();
        Ok(match find(index, index.progress().complete)? {
            FrameLookup::Frame(k) => FrameAt::Frame(k),
            FrameLookup::BeforeFirst | FrameLookup::NoVideo => FrameAt::None,
            FrameLookup::Pending if ended => FrameAt::None,
            FrameLookup::Pending => FrameAt::Pending,
        })
    }
}

impl MediaFile for TsMedia {
    fn format(&self) -> FormatKind {
        self.kind
    }

    fn downloaded(&self) -> bool {
        self.downloaded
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
        if self.encrypted {
            return None;
        }
        self.file
            .source(u16::try_from(video).ok()?)
            .map(|s| Arc::new(s) as Arc<dyn AuSource>)
    }

    fn index_source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        let src = self.file.source(u16::try_from(video).ok()?)?;
        Some(if self.encrypted {
            Arc::new(IndexOnly(Arc::new(src))) as Arc<dyn AuSource>
        } else {
            Arc::new(src) as Arc<dyn AuSource>
        })
    }

    fn progress(&self) -> Progress {
        self.file.index().progress()
    }

    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let r = first_frame(
            &self.closed,
            || self.file.index().pass_ended(),
            |t| self.file.wait_first_frame(t),
        );
        after_wait(&self.closed, r)
    }

    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        let pid = u16::try_from(video).map_err(|_| AlignError::UnknownVideo)?;
        Ok(self.file.index().aligned(pid, pres_idx)?)
    }

    fn store(&self) -> &Arc<Store> {
        self.file.index().store()
    }

    /// Arrête le contrôle de syntaxe et l'analyse de transport (leurs fils, arrêtés avant que
    /// l'index soit annulé et la base supprimée sous eux, finissent `Cancelled`), puis
    /// l'indexation, puis supprime la base. Rien n'est attendu ni écrit : les arrêts sont ceux
    /// qui n'attendent pas l'écrivain (`stop`, pas `cancel`, qui valide `Cancelled` en base et
    /// attendrait un écrivain en retard), la base étant supprimée aussitôt.
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(session) = &self.session {
            session.store(true, Ordering::SeqCst);
        }
        self.syntax.stop();
        self.timing.stop();
        self.buffers.stop();
        self.transport.stop();
        self.file.cancel();
        self.store().discard();
    }

    /// Entrée de l'index et détail : `offset` et `packet` désignent le paquet qui porte le début
    /// du PES de l'image (son numéro est déduit de celui du paquet du 1er octet de l'image, à la
    /// période des paquets) ; `pts` est le PTS du flux (`AuInfo::pts_raw`).
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        let Ok(pid) = u16::try_from(video) else {
            return Ok(None);
        };
        let index = self.file.index();
        let Some(entry) = index.with_video(pid, |v| v.entry(decode_idx)).flatten() else {
            return Ok(None);
        };
        let Some(au) = index.au(pid, decode_idx)? else {
            return Ok(None);
        };
        let stride = index.format().size() as u64;
        let behind = au.start.packet_offset.saturating_sub(au.pes_packet) / stride;
        Ok(Some(FrameInfo {
            entry,
            offset: au.pes_packet,
            packet: Some(au.packet_index.saturating_sub(behind)),
            pts: (au.pts_source != ma_core::StampSource::Unknown).then_some(au.pts_raw),
            dts: au.dts,
            pts_estimated: au.pts_estimated,
            size: au.size,
            damaged: au.damaged,
            params: au.params,
            fields: au.fields,
            captions: au.captions,
            integrity: au.integrity,
            pts_source: au.pts_source,
            dts_estimated: au.dts_estimated,
            reference: au.reference,
            depends_on: au.depends_on,
        }))
    }

    fn cancel_index(&self) {
        self.file.cancel();
    }

    fn index_end(&self) -> Option<Result<(), OpenError>> {
        self.file.index_end().map(|r| {
            r.map_err(|e| match index_error(e) {
                OpenError::Abandoned if self.full.load(Ordering::Relaxed) => {
                    OpenError::WorkspaceFull
                }
                e => e,
            })
        })
    }

    fn ts_structure(&self) -> Option<(TsStructure, u32)> {
        let (structure, generation) = self.file.index().structure_marked();
        Some((structure, structure_generation(generation)))
    }

    fn reference_video(&self, program: u16) -> Option<u32> {
        self.file.index().reference_video(program).map(u32::from)
    }

    fn frame_at_on(
        &self,
        lane: ReadLane,
        program: u16,
        offset: u64,
    ) -> Result<Option<u32>, StoreError> {
        Ok(match self.locate_frame_on(lane, program, offset)? {
            FrameAt::Frame(k) => Some(k),
            FrameAt::None | FrameAt::Pending => None,
        })
    }

    fn locate_frame_on(
        &self,
        lane: ReadLane,
        program: u16,
        offset: u64,
    ) -> Result<FrameAt, StoreError> {
        self.locate(|index, complete| index.frame_at(lane, program, offset, complete))
    }

    fn locate_in_video_on(
        &self,
        lane: ReadLane,
        video: u32,
        offset: u64,
    ) -> Result<FrameAt, StoreError> {
        let Ok(pid) = u16::try_from(video) else {
            return Ok(FrameAt::None);
        };
        self.locate(|index, complete| index.frame_of(lane, pid, offset, complete))
    }

    /// Même règle que [`MediaFile::locate_in_video_on`] : la dernière image n'a pas de fin que si
    /// l'index est complet.
    fn frame_span_on(
        &self,
        lane: ReadLane,
        video: u32,
        decode_idx: u32,
    ) -> Result<Option<(u64, Option<u64>)>, StoreError> {
        let Ok(pid) = u16::try_from(video) else {
            return Ok(None);
        };
        let index = self.file.index();
        index.frame_span(lane, pid, decode_idx, index.progress().complete)
    }

    fn transport(&self) -> Option<Arc<TransportAnalysis>> {
        Some(Arc::clone(&self.transport))
    }

    /// `None` pour une variante SAMPLE-AES (tranches chiffrées).
    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        if self.encrypted {
            return None;
        }
        let source = self.file.source(u16::try_from(video).ok()?)?;
        Some(Arc::new(SyntaxAccess::ts(source, Arc::clone(self.store()))))
    }

    fn syntax_background(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        if self.encrypted {
            return None;
        }
        let source = self.file.source(u16::try_from(video).ok()?)?;
        let acc = SyntaxAccess::ts(source, Arc::clone(self.store()));
        Some(Arc::new(acc.background(Arc::clone(&self.background))))
    }

    fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> {
        (!self.encrypted).then(|| Arc::clone(&self.syntax))
    }

    fn buffers_analysis(&self) -> Option<Arc<BuffersAnalysis>> {
        Some(Arc::clone(&self.buffers))
    }

    fn timing_analysis(&self) -> Option<Arc<TimingAnalysis>> {
        Some(Arc::clone(&self.timing))
    }

    fn ott(&self) -> Option<&OttMedia> {
        self.ott.as_ref()
    }

    fn ts_index(&self) -> Option<&Arc<TsIndex>> {
        Some(self.file.index())
    }

    fn read_bytes(&self, offset: u64, buf: &mut [u8]) -> Option<Result<(), ma_io::IoError>> {
        Some(self.file.io().read_exact_at(offset, buf))
    }
}

// ------------------------------------------------------------------ ES bruts

/// Lecteur des flux élémentaires vidéo bruts (H.264, HEVC, MPEG-2, STRUCT.OPEN.03). Une tête
/// qui est celle d'un TS n'en est jamais un, même si ce lecteur est essayé avant [`TsReader`] :
/// la règle de synchronisation TS (`ma_ts::detect_format`, seule du moteur, sur toute la tête)
/// est appliquée avant `ma_es::detect_es`. Le contrôle de syntaxe vidéo est lancé selon
/// `syntax`, relu par `background_reader` (voir la documentation du module) ; `Default` :
/// [`DEFAULT_SYNTAX_LAUNCH`], aucune enveloppe.
#[derive(Clone)]
pub struct EsReader {
    pub syntax: Launch,
    pub background_reader: Option<BackgroundReader>,
}

impl std::fmt::Debug for EsReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EsReader")
            .field("syntax", &self.syntax)
            .field(
                "background_reader",
                &wrap_name(self.background_reader.as_ref()),
            )
            .finish()
    }
}

impl Default for EsReader {
    fn default() -> EsReader {
        EsReader {
            syntax: DEFAULT_SYNTAX_LAUNCH,
            background_reader: None,
        }
    }
}

impl FormatReader for EsReader {
    fn name(&self) -> &'static str {
        RAW_ES_READER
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
        let file = EsFile::start_with_syntax(input.source, codec, store, syntax_level(self.syntax));
        Ok(Box::new(EsMedia::new(
            file,
            self.syntax,
            self.background_reader.as_ref(),
        )))
    }
}

/// ES brut ouvert : une piste vidéo, [`ES_TRACK`], sans programme ni autre piste.
struct EsMedia {
    file: EsFile,
    syntax: Arc<SyntaxAnalysis>,
    timing: Arc<TimingAnalysis>,
    buffers: Arc<BuffersAnalysis>,
    /// Lecteur des passes de fond (accès de fond à la syntaxe).
    background: Arc<dyn ReadAt>,
    closed: AtomicBool,
}

impl EsMedia {
    fn new(file: EsFile, launch: Launch, wrap: Option<&BackgroundReader>) -> EsMedia {
        let reader = background(wrap, file.reader());
        let syntax = Arc::new(SyntaxAnalysis::es(
            launch,
            file.source(),
            Arc::clone(&reader),
        ));
        EsMedia {
            file,
            timing: Arc::new(syntax.timing()),
            buffers: Arc::new(syntax.buffers()),
            syntax,
            background: reader,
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
            id: ES_TRACK,
            codec: self.file.codec(),
            program: None,
        }]
    }

    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        (video == ES_TRACK).then(|| Arc::new(self.file.source()) as Arc<dyn AuSource>)
    }

    fn progress(&self) -> Progress {
        self.file.progress()
    }

    /// Indexation complète sans image ⇒ `NoVideo`.
    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let r = first_frame(
            &self.closed,
            || self.file.index().pass_ended(),
            |t| self.file.wait_first_frame(t),
        );
        after_wait(&self.closed, r)
    }

    /// Aucune autre piste : `tracks` est vide. `order` vaut `PtsOrder::Decode` : `time` est la
    /// clé interne de l'image (`decode_idx × ES_PTS_STEP`, jamais un horodatage : spec M2b §10.2,
    /// C25) et `duration` son pas.
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        if video != ES_TRACK {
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
            start_lost: None,
            tracks: Vec::new(),
        })
    }

    fn store(&self) -> &Arc<Store> {
        self.file.store()
    }

    /// Arrête le contrôle de syntaxe, puis l'indexation, puis supprime la base, sans rien
    /// attendre (voir `TsMedia::close`).
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.syntax.stop();
        self.timing.stop();
        self.buffers.stop();
        self.file.cancel();
        self.file.store().discard();
    }

    /// `offset` : début de l'entrée ; ni paquet, ni horodatage (ordre de décodage seul).
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        if video != ES_TRACK {
            return Ok(None);
        }
        let index = self.file.index();
        let Some(entry) = index.entry(decode_idx) else {
            return Ok(None);
        };
        let Some(au) = index.au(decode_idx)? else {
            return Ok(None);
        };
        Ok(Some(FrameInfo {
            entry,
            offset: au.start,
            packet: None,
            pts: None,
            dts: None,
            pts_estimated: false,
            size: au.size,
            damaged: false,
            params: au.params,
            fields: au.fields,
            captions: au.captions,
            integrity: ma_core::Integrity::Whole,
            pts_source: ma_core::StampSource::Read,
            dts_estimated: None,
            reference: false,
            depends_on: None,
        }))
    }

    fn cancel_index(&self) {
        self.file.cancel();
    }

    fn index_end(&self) -> Option<Result<(), OpenError>> {
        self.file.index_end().map(|r| r.map_err(index_error))
    }

    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        (video == ES_TRACK).then(|| Arc::new(self.file.syntax()))
    }

    fn syntax_background(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        (video == ES_TRACK)
            .then(|| Arc::new(self.file.syntax().background(Arc::clone(&self.background))))
    }

    fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> {
        Some(Arc::clone(&self.syntax))
    }

    fn buffers_analysis(&self) -> Option<Arc<BuffersAnalysis>> {
        Some(Arc::clone(&self.buffers))
    }

    fn timing_analysis(&self) -> Option<Arc<TimingAnalysis>> {
        Some(Arc::clone(&self.timing))
    }
}

/// Index d'une piste chiffrée (SAMPLE-AES) : images connues, AU jamais lues (leurs octets sont
/// chiffrés ; aucune clé n'est récupérée).
pub(crate) struct IndexOnly(pub(crate) Arc<dyn AuSource>);

impl AuSource for IndexOnly {
    fn codec(&self) -> ma_core::Codec {
        self.0.codec()
    }

    fn codec_at(&self, decode_idx: u32) -> ma_core::Codec {
        self.0.codec_at(decode_idx)
    }
    fn len(&self) -> u32 {
        self.0.len()
    }

    fn entry(&self, decode_idx: u32) -> Option<ma_core::FrameEntry> {
        self.0.entry(decode_idx)
    }

    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.0.decode_idx_of(pres_idx)
    }

    fn read_au(&self, _decode_idx: u32, _buf: &mut Vec<u8>) -> Result<(), ma_core::AuReadError> {
        Err(ma_core::AuReadError::Other {
            kind: std::io::ErrorKind::Unsupported,
            detail: "contenu chiffré".to_owned(),
        })
    }

    fn pts_order(&self) -> ma_core::PtsOrder {
        self.0.pts_order()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::Codec;
    use ma_io::IoError;
    use ma_store::StoreError;
    use ma_ts::{PacketObserver, TsIndex};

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
            AlignError::from(Ts::NoReferenceFrame),
            AlignError::NoReferenceFrame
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
                ma_io::Source::File(ma_io::FileSource::open(&path).unwrap()),
                Codec::H264,
                ws.create_store(ma_store::StoreOptions::default()).unwrap(),
            ),
            Launch::WithIndex,
            None,
        );
        assert!(matches!(media.wait_first_frame(), Err(OpenError::NoVideo)));
        assert!(matches!(
            media.alignment(ES_TRACK, 0),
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
            ts.sources(),
            ts.reader(),
            None,
        ));
        let media = TsMedia {
            file: ts,
            kind: FormatKind::Ts { format, start },
            transport: Arc::clone(&transport),
            timing: Arc::new(syntax.timing()),
            buffers: Arc::new(syntax.buffers()),
            syntax,
            background: Arc::clone(&slow) as Arc<dyn ReadAt>,
            closed: AtomicBool::new(false),
            ott: None,
            session: None,
            encrypted: false,
            downloaded: false,
            full: Arc::new(AtomicBool::new(false)),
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

    /// Observateur de la passe d'indexation qui la retient à sa 1re publication (avant la fin)
    /// portant une image, jusqu'à un signal. À chaque point de contrôle (cadence de données)
    /// tant qu'aucune image n'est publiée, il attend une période de publication : une
    /// publication suit donc ce point, quelle que soit la vitesse de la machine.
    struct HoldAtFirstFrame {
        entered: Option<std::sync::mpsc::Sender<()>>,
        release: std::sync::mpsc::Receiver<()>,
    }

    fn has_frame(index: &TsIndex) -> bool {
        index
            .videos()
            .iter()
            .any(|&(pid, _)| index.with_video(pid, ma_ts::VideoIndex::published) > Some(0))
    }

    impl PacketObserver for HoldAtFirstFrame {
        fn event(&mut self, _: &ma_ts::ScanEvent<'_>, _: Option<i64>) {}

        fn checkpoint(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
            if done > 0 && !has_frame(index) {
                std::thread::sleep(ma_ts::IndexOptions::default().publish_every);
            }
            Ok(())
        }

        fn publish(&mut self, index: &TsIndex, _done: u64) -> Result<(), StoreError> {
            if has_frame(index)
                && let Some(entered) = self.entered.take()
            {
                let _ = entered.send(());
                let _ = self
                    .release
                    .recv_timeout(std::time::Duration::from_secs(60));
            }
            Ok(())
        }

        fn finish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
            Ok(())
        }

        fn abort(&mut self, _: ma_store::RunStatus) {}
    }

    /// `cancel_index` arrête l'indexation sans fermer : l'index publié reste lisible, la base
    /// reste. L'indexation est retenue à sa 1re publication portant une image (avant la fin du
    /// fichier) pendant l'annulation : déterministe, quelle que soit la vitesse de la machine.
    #[test]
    fn cancel_index_keeps_the_published_index() {
        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let path = ma_testkit::corpus_file("tr_cc");
        let (file, format, start) = ma_ts::probe(&path).unwrap();
        let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
        let opts = AnalysisOptions {
            tr: Launch::OnDemand,
            bitrate: Launch::OnDemand,
            ..AnalysisOptions::default()
        };
        let (transport, mut observers) =
            TransportAnalysis::prepare(Arc::clone(&store), format, start, file.len(), opts)
                .unwrap();
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        observers.push(Box::new(HoldAtFirstFrame {
            entered: Some(entered_tx),
            release: release_rx,
        }));
        let ts = TsFile::start_observed(file, format, start, store, observers);
        let reader = ts.reader();
        transport.attach(Arc::clone(ts.index()), Arc::clone(&reader));
        let syntax = Arc::new(SyntaxAnalysis::ts(
            Launch::OnDemand,
            ts.sources(),
            Arc::clone(&reader),
            None,
        ));
        let media = TsMedia {
            file: ts,
            kind: FormatKind::Ts { format, start },
            transport,
            timing: Arc::new(syntax.timing()),
            buffers: Arc::new(syntax.buffers()),
            syntax,
            background: reader,
            closed: AtomicBool::new(false),
            ott: None,
            session: None,
            encrypted: false,
            downloaded: false,
            full: Arc::new(AtomicBool::new(false)),
        };
        entered
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("aucune publication avant la fin");
        let video = media.wait_first_frame().unwrap();
        media.cancel_index();
        release.send(()).unwrap();
        let t0 = std::time::Instant::now();
        let end = loop {
            if let Some(end) = media.index_end() {
                break end;
            }
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(60),
                "indexation non arrêtée"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert!(matches!(end, Err(OpenError::Abandoned)), "{end:?}");
        let p = media.progress();
        assert!(!p.complete, "indexation allée au bout : {p:?}");
        assert!(p.bytes_done < p.bytes_total);
        let src = media.source(video).unwrap();
        assert!(!src.is_empty());
        let mut buf = Vec::new();
        src.read_au(0, &mut buf).unwrap();
        assert_ne!(buf.len(), 0);
        assert!(media.frame_info(video, 0).unwrap().is_some());
        assert!(!media.store().is_discarded());
        media.close();
        assert!(media.store().is_discarded());
    }

    /// La génération de la structure repart de 0 après `u32::MAX` au lieu de se figer : deux
    /// générations successives restent différentes.
    #[test]
    fn structure_generation_wraps_instead_of_freezing() {
        let max = u64::from(u32::MAX);
        assert_eq!(structure_generation(7), 7);
        assert_eq!(structure_generation(max), u32::MAX);
        assert_eq!(structure_generation(max + 1), 0);
        assert_ne!(structure_generation(max + 1), structure_generation(max + 2));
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
