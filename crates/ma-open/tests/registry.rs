//! Registre de formats (spec M2b §3.3) : détection par le contenu, erreurs d'ouverture
//! identifiées (STRUCT.OPEN.04), ES bruts (STRUCT.OPEN.03), lecteur qui ouvre d'autres
//! ressources par le `Resolver` (anti-objectif : registre « fichier unique » ou « TS »).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Alignment, AuSource, Codec, Progress, PtsOrder};
use ma_io::{IoError, Source};
use ma_open::{
    AlignError, ES_TRACK, FormatKind, FormatReader, FrameAt, FrameInfo, FsResolver, Input,
    Location, MESSAGES, MediaFile, OpenError, Registry, Resolver, RootKind, TsReader, VideoTrack,
};
use ma_store::{RunKind, RunStatus, Store, StoreError, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_tr101290::{AnalysisOptions, AnalyzeError, Launch, TrConfig};
use ma_ts::PacketFormat;
use ma_ts::testutil::{pat, pmt, psi_packets};

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn fs() -> Arc<dyn Resolver> {
    Arc::new(FsResolver)
}

fn open(reg: &Registry, path: &Path, ws: &Arc<Workspace>) -> Result<Box<dyn MediaFile>, OpenError> {
    reg.open(
        Location::File(path.to_owned()),
        fs(),
        ws,
        StoreOptions::default(),
    )
}

/// Numéro `n` de la base `<instance>-<n>.sqlite` du média (rang de création dans l'espace).
fn store_number(f: &dyn MediaFile, ws: &Workspace) -> u32 {
    let name = f
        .store()
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let prefix = format!("{}-", ws.instance());
    name.strip_prefix(&prefix)
        .and_then(|r| r.strip_suffix(".sqlite"))
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("nom de base inattendu : {name}"))
}

/// Bases (`*.sqlite`) présentes dans le dossier de l'espace de travail.
fn bases(ws: &Workspace) -> usize {
    std::fs::read_dir(ws.dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "sqlite"))
        .count()
}

fn running_as_root() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|s| {
        s.lines()
            .any(|l| l.starts_with("Uid:") && l.split_whitespace().nth(1) == Some("0"))
    })
}

/// Attend la fin de l'indexation (bornée à 60 s).
fn wait_complete(f: &dyn MediaFile) -> Progress {
    let t0 = Instant::now();
    loop {
        let p = f.progress();
        if p.complete {
            return p;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation trop longue"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[ma_trace::covers("STRUCT.OPEN.04")]
#[test]
fn empty_text_and_unreadable_files_are_reported() {
    let reg = Registry::mvp();
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();

    let empty = dir.path().join("vide.ts");
    std::fs::write(&empty, []).unwrap();
    let e = open(&reg, &empty, &ws).err().unwrap();
    assert!(matches!(e, OpenError::Empty), "{e:?}");
    assert_eq!(e.message_id(), "open-empty");

    let text = dir.path().join("notes.ts");
    std::fs::write(
        &text,
        "Ceci est un fichier texte, ni un flux de transport ni un flux élémentaire.\n".repeat(500),
    )
    .unwrap();
    let e = open(&reg, &text, &ws).err().unwrap();
    assert!(matches!(e, OpenError::Unrecognized), "{e:?}");
    assert_eq!(e.message_id(), "open-unrecognized");

    let missing = open(&reg, &dir.path().join("absent.ts"), &ws)
        .err()
        .unwrap();
    assert!(matches!(missing, OpenError::NotFound), "{missing:?}");
    assert_eq!(missing.message_id(), "open-not-found");

    if running_as_root() {
        eprintln!("exécuté en root : cas accès refusé non vérifiable");
    } else {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.path().join("verrouille.ts");
        std::fs::copy(corpus_file("ts_ref"), &locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let e = open(&reg, &locked, &ws).err().unwrap();
        assert!(matches!(e, OpenError::AccessDenied), "{e:?}");
        assert_eq!(e.message_id(), "open-access-denied");
    }
    assert_eq!(bases(&ws), 0, "aucune base ne reste après les échecs");

    // L'application reste utilisable : même registre, même espace de travail. Sa base porte le
    // 1er numéro de l'espace : aucune base n'a été **créée** par les échecs (une base créée
    // puis supprimée aurait consommé un numéro).
    let f = open(&reg, &corpus_file("h264_720p_closed"), &ws).unwrap();
    assert_eq!(store_number(&*f, &ws), 0, "{}", f.store().path().display());
    let pid = f.wait_first_frame().unwrap();
    assert!(!f.source(pid).unwrap().is_empty());
    assert_eq!(bases(&ws), 1);
    f.close();
    assert_eq!(bases(&ws), 0, "close supprime la base");
}

#[test]
fn ts_files_open_as_ts() {
    let reg = Registry::mvp();
    let ws = workspace();
    for (name, want) in [
        ("ts_ref", PacketFormat::Ts188),
        ("ts204_h264", PacketFormat::Rs204),
        ("tts_h264", PacketFormat::Tts192),
    ] {
        let f = open(&reg, &corpus_file(name), &ws).unwrap();
        let FormatKind::Ts { format, start } = f.format() else {
            panic!("{name} : {:?}", f.format());
        };
        assert_eq!(format, want, "{name}");
        if name == "ts_ref" {
            assert_eq!(start, 0);
        }
        assert_eq!(
            f.format().root(),
            RootKind::TransportStream { format: want }
        );
        let pid = f.wait_first_frame().unwrap();
        let videos = f.videos();
        let track = videos.iter().find(|v| v.id == pid).unwrap();
        assert!(track.program.is_some(), "{name} : {track:?}");
        assert!(!f.source(pid).unwrap().is_empty(), "{name}");
        assert!(f.source(0x1FFF).is_none());
        assert!(f.source(0x1_0000).is_none(), "identifiant hors des PID");
        f.close();
    }
    assert_eq!(bases(&ws), 0);
}

#[ma_trace::covers("STRUCT.OPEN.03")]
#[test]
fn raw_es_open_as_raw_es() {
    let reg = Registry::mvp();
    let ws = workspace();
    for (name, codec) in [
        ("es_h264", Codec::H264),
        ("es_hevc", Codec::Hevc),
        ("es_mpeg2", Codec::Mpeg2),
        ("es_h264_bin", Codec::H264),
    ] {
        let f = open(&reg, &corpus_file(name), &ws).unwrap();
        assert_eq!(f.format(), FormatKind::RawEs(codec), "{name}");
        // Racine de l'arbre côté moteur (C30) : « Fichier ES brut » et son codec.
        assert_eq!(f.format().root(), RootKind::RawEs { codec }, "{name}");
        assert_eq!(
            f.videos(),
            vec![VideoTrack {
                id: ES_TRACK,
                codec,
                program: None
            }],
            "{name}"
        );
        let es = ES_TRACK;
        assert_eq!(f.wait_first_frame().unwrap(), es, "{name}");
        let src = f.source(es).unwrap();
        assert!(!src.is_empty(), "{name}");
        assert_eq!(src.codec(), codec);
        assert!(f.source(es + 1).is_none());
        // ES brut : aucune autre piste.
        let a: Alignment = f.alignment(es, 0).unwrap();
        assert!(a.tracks.is_empty(), "{name}");
        // `time` est une clé interne, et l'alignement le dit (C25).
        assert_eq!(a.order, PtsOrder::Decode, "{name}");
        assert!(matches!(
            f.alignment(es + 1, 0),
            Err(AlignError::UnknownVideo)
        ));
        assert!(matches!(
            f.alignment(es, u32::MAX),
            Err(AlignError::NotPublished)
        ));
        f.close();
    }
    assert_eq!(bases(&ws), 0);
}

#[test]
fn detection_ignores_extension() {
    let reg = Registry::mvp();
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();
    let ts = dir.path().join("x.h264");
    std::fs::copy(corpus_file("ts_ref"), &ts).unwrap();
    let es = dir.path().join("x.ts");
    std::fs::copy(corpus_file("es_h264"), &es).unwrap();

    // `probe` seul ne crée aucune base.
    let (input, _, kind) = reg.probe(Location::File(ts.clone()), fs()).unwrap();
    assert!(matches!(kind, FormatKind::Ts { .. }), "{kind:?}");
    assert_eq!(input.location, Location::File(ts.clone()));
    assert!(!input.head.is_empty() && input.head.len() <= ma_open::PROBE_BYTES);
    assert_eq!(bases(&ws), 0);
    drop(input);

    let f = open(&reg, &ts, &ws).unwrap();
    assert_eq!(store_number(&*f, &ws), 0, "probe n'a créé aucune base");
    assert!(
        matches!(f.format(), FormatKind::Ts { .. }),
        "{:?}",
        f.format()
    );
    f.close();
    let f = open(&reg, &es, &ws).unwrap();
    assert_eq!(f.format(), FormatKind::RawEs(Codec::H264));
    f.close();
}

#[test]
fn ts_media_file_exposes_alignment() {
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &corpus_file("ts_tracks"), &ws).unwrap();
    assert_eq!(f.wait_first_frame().unwrap(), 0x100);
    wait_complete(&*f);
    let a = f.alignment(0x100, 10).unwrap();
    assert_eq!(a.tracks.len(), 7, "{a:?}");
    assert_eq!(a.order, PtsOrder::Presentation);
    assert!(matches!(
        f.alignment(0x1FFF, 10),
        Err(AlignError::UnknownVideo)
    ));
    assert!(matches!(
        f.alignment(0x1_0000, 10),
        Err(AlignError::UnknownVideo)
    ));
    f.close();
}

#[test]
fn ts_media_file_locates_positions_in_frames() {
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &corpus_file("ts_ref"), &ws).unwrap();
    wait_complete(&*f);
    let track = f.videos().into_iter().next().expect("piste");
    let program = track.program.expect("programme");
    assert_eq!(f.reference_video(program), Some(track.id));
    assert_eq!(f.reference_video(program.wrapping_add(1)), None);
    for k in [0, 5, 40] {
        let at = f.frame_info(track.id, k).unwrap().expect("image").offset;
        assert_eq!(f.frame_at(program, at).unwrap(), Some(k), "image {k}");
    }
    assert_eq!(f.frame_at(program.wrapping_add(1), 0).unwrap(), None);
    // `frame_at_on` : même réponse, lue sur la voie demandée seulement.
    let at = f.frame_info(track.id, 5).unwrap().expect("image").offset;
    let (query, analysis) = (
        f.store().lane_reads(ma_store::ReadLane::Query),
        f.store().lane_reads(ma_store::ReadLane::Analysis),
    );
    assert_eq!(
        f.frame_at_on(ma_store::ReadLane::Analysis, program, at)
            .unwrap(),
        Some(5)
    );
    assert_eq!(f.store().lane_reads(ma_store::ReadLane::Query), query);
    assert!(f.store().lane_reads(ma_store::ReadLane::Analysis) > analysis);
    f.close();
    let es = open(&reg, &corpus_file("es_h264"), &ws).unwrap();
    assert_eq!(es.reference_video(1), None);
    assert_eq!(es.frame_at(1, 0).unwrap(), None);
    es.close();
}

/// TS valide sans aucun flux vidéo (PAT et PMT d'un seul flux audio).
fn audio_only() -> Vec<u8> {
    let mut v = Vec::new();
    for cc in 0..8u8 {
        for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), cc) {
            v.extend_from_slice(&p);
        }
        for p in psi_packets(0x1000, &pmt(1, 0, 0x101, &[], &[(0x0F, 0x101, &[])]), cc) {
            v.extend_from_slice(&p);
        }
    }
    v
}

#[test]
fn files_without_video_are_no_video() {
    let reg = Registry::mvp();
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();
    let audio = dir.path().join("audio.ts");
    std::fs::write(&audio, audio_only()).unwrap();
    let f = open(&reg, &audio, &ws).unwrap();
    let e = f.wait_first_frame().unwrap_err();
    assert!(matches!(e, OpenError::NoVideo), "{e:?}");
    assert_eq!(e.message_id(), "open-no-video");
    f.close();

    assert_eq!(bases(&ws), 0);
}

/// Début d'un ES brut jusqu'à sa première tranche (exclue) : jeux de paramètres, AUD, SEI.
fn parameter_sets_only(es: &[u8], codec: Codec) -> Vec<u8> {
    let is_slice = |header: u8| match codec {
        Codec::H264 => matches!(header & 0x1F, 1..=5),
        _ => (header >> 1) & 0x3F < 32,
    };
    let first_slice = (3..es.len())
        .find(|&i| es[i - 3..i] == [0, 0, 1] && is_slice(es[i]))
        .expect("tranche");
    // Le code de début de la tranche (et son `zero_byte`) n'est pas gardé.
    let mut end = first_slice - 3;
    while end > 0 && es[end - 1] == 0 {
        end -= 1;
    }
    es[..end].to_vec()
}

/// ES H.264 ou HEVC fait seulement de jeux de paramètres : détecté comme ES brut, mais sans
/// aucune image, donc `NoVideo` (et non une entrée sans tranche).
#[test]
fn raw_es_with_parameter_sets_only_is_no_video() {
    let reg = Registry::mvp();
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();
    for (name, codec) in [("es_h264", Codec::H264), ("es_hevc", Codec::Hevc)] {
        let es = std::fs::read(corpus_file(name)).unwrap();
        let params = parameter_sets_only(&es, codec);
        assert!(!params.is_empty(), "{name}");
        let path = dir.path().join(format!("{name}_params"));
        std::fs::write(&path, &params).unwrap();
        let f = open(&reg, &path, &ws).unwrap();
        assert_eq!(f.format(), FormatKind::RawEs(codec), "{name}");
        let e = f.wait_first_frame().unwrap_err();
        assert!(matches!(e, OpenError::NoVideo), "{name} : {e:?}");
        f.close();
    }
    assert_eq!(bases(&ws), 0);
}

#[test]
fn closed_file_reports_abandoned() {
    let reg = Registry::mvp();
    let ws = workspace();
    for name in ["ts_ref", "es_h264"] {
        let f = open(&reg, &corpus_file(name), &ws).unwrap();
        f.close();
        assert!(f.store().is_discarded(), "{name}");
        let e = f.wait_first_frame().unwrap_err();
        assert!(matches!(e, OpenError::Abandoned), "{name} : {e:?}");
        assert_eq!(e.message_id(), "open-abandoned");
        f.close(); // idempotent
    }
    assert_eq!(bases(&ws), 0);
}

#[test]
fn unusable_workspace_is_a_workspace_error() {
    let reg = Registry::mvp();
    let ws = workspace();
    let dir = ws.dir().to_owned();
    // Dossier de travail supprimé sous l'espace : la base ne peut pas être créée.
    std::fs::remove_dir_all(&dir).unwrap();
    let e = open(&reg, &corpus_file("ts_ref"), &ws).err().unwrap();
    assert!(matches!(e, OpenError::Workspace(_)), "{e:?}");
    assert_eq!(e.message_id(), "open-workspace");
    std::fs::create_dir_all(&dir).unwrap();
}

// ------------------------------------------------------------------ lecteur de playlist de test

/// Résolveur qui note chaque ressource ouverte (et délègue au système de fichiers).
#[derive(Default)]
struct Recording {
    opened: Mutex<Vec<Location>>,
}

impl Resolver for Recording {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(loc.clone());
        FsResolver.open(loc)
    }
}

/// Lecteur de test : une « playlist » `#EXTM3U` dont la 2e ligne nomme un segment TS, ouvert
/// par le `Resolver` (comme le fera HLS en M8).
struct Playlist;

/// `MediaFile` d'un segment, présenté comme la playlist.
struct PlaylistMedia(Box<dyn MediaFile>);

impl MediaFile for PlaylistMedia {
    fn format(&self) -> FormatKind {
        FormatKind::Other("test-playlist")
    }
    fn videos(&self) -> Vec<VideoTrack> {
        self.0.videos()
    }
    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.0.source(video)
    }
    fn progress(&self) -> Progress {
        self.0.progress()
    }
    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        self.0.wait_first_frame()
    }
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        self.0.alignment(video, pres_idx)
    }
    fn store(&self) -> &Arc<Store> {
        self.0.store()
    }
    fn close(&self) {
        self.0.close();
    }
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        self.0.frame_info(video, decode_idx)
    }
    fn cancel_index(&self) {
        self.0.cancel_index();
    }
    fn index_end(&self) -> Option<Result<(), OpenError>> {
        self.0.index_end()
    }
}

impl FormatReader for Playlist {
    fn name(&self) -> &'static str {
        "test-playlist"
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        head.starts_with(b"#EXTM3U")
            .then_some(FormatKind::Other("test-playlist"))
    }

    fn open(
        &self,
        input: Input,
        _kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let text = String::from_utf8_lossy(&input.head).into_owned();
        let line = text.lines().nth(1).ok_or(OpenError::Unrecognized)?;
        let Location::File(list) = &input.location else {
            return Err(OpenError::Unrecognized);
        };
        let segment: PathBuf = list.parent().unwrap_or(Path::new("")).join(line.trim());
        let seg = Input::open(Location::File(segment), Arc::clone(&input.resolver))?;
        let ts = TsReader::default();
        let kind = ts.detect(&seg.head).ok_or(OpenError::Unrecognized)?;
        Ok(Box::new(PlaylistMedia(ts.open(seg, kind, store)?)))
    }
}

#[test]
fn reader_can_open_other_locations_through_the_resolver() {
    let mut readers: Vec<Box<dyn FormatReader>> = vec![Box::new(Playlist)];
    readers.extend(Registry::mvp_readers());
    let reg = Registry::with(readers);
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(corpus_file("ts_ref"), dir.path().join("seg0.ts")).unwrap();
    let list = dir.path().join("list.m3u8");
    std::fs::write(&list, "#EXTM3U\nseg0.ts\n").unwrap();

    let resolver = Arc::new(Recording::default());
    let f = reg
        .open(
            Location::File(list.clone()),
            Arc::clone(&resolver) as Arc<dyn Resolver>,
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    assert_eq!(f.format(), FormatKind::Other("test-playlist"));
    assert_eq!(f.format().root(), RootKind::Other("test-playlist"));
    let pid = f.wait_first_frame().unwrap();
    assert!(!f.source(pid).unwrap().is_empty());
    assert_eq!(
        *resolver.opened.lock().unwrap(),
        vec![
            Location::File(list),
            Location::File(dir.path().join("seg0.ts"))
        ],
        "la playlist et son segment sont ouverts par le Resolver"
    );
    assert_eq!(
        reg.detect(b"#EXTM3U\n"),
        Some((0, FormatKind::Other("test-playlist")))
    );
    f.close();
}

#[test]
fn registry_order_and_names() {
    let reg = Registry::mvp();
    // M8a (Tâche 11) : le lecteur HLS (tête `#EXTM3U`) passe avant le TS et les ES bruts ; M8b
    // (Tâche 8) : le lecteur BMFF juste après lui ; M8d (Tâche 6, R35) : le lecteur DASH entre
    // les deux.
    assert_eq!(reg.names(), vec!["hls", "dash", "bmff", "ts", "raw-es"]);
    assert_eq!(
        reg.detect(b"\xEF\xBB\xBF#EXTM3U\n#EXT-X-VERSION:3\n"),
        Some((0, FormatKind::Other("hls")))
    );
    let mp4 = std::fs::read(corpus_file("mp4_h264_aac")).unwrap();
    assert_eq!(
        reg.detect(&mp4),
        Some((2, FormatKind::Bmff(ma_open::BmffKind::Mp4)))
    );
    let ts = std::fs::read(corpus_file("ts_ref")).unwrap();
    assert!(matches!(reg.detect(&ts), Some((3, FormatKind::Ts { .. }))));
    let es = std::fs::read(corpus_file("es_hevc")).unwrap();
    assert_eq!(reg.detect(&es), Some((4, FormatKind::RawEs(Codec::Hevc))));
    let mpd = std::fs::read(corpus_file("dash_template_number")).unwrap();
    assert_eq!(reg.detect(&mpd), Some((1, FormatKind::Other("dash"))));
    assert_eq!(reg.detect(b"texte"), None);
    // Même placé en tête, le lecteur d'ES ne prend jamais un TS pour un ES brut (une seule règle
    // de synchronisation TS, celle de `ma_ts::detect_format`, sur toute la tête).
    let mut readers = Registry::mvp_readers();
    readers.reverse();
    let reversed = Registry::with(readers);
    assert!(matches!(
        reversed.detect(&ts),
        Some((1, FormatKind::Ts { .. }))
    ));
    // TS précédé de plus de 64 Kio d'octets parasites qui contiennent un SPS et un PPS H.264 :
    // reconnu comme TS, jamais comme ES brut.
    let es_head = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut late = es_head[..100_000].to_vec();
    late.extend_from_slice(&ts[..20 * 188]);
    assert!(
        matches!(reversed.detect(&late), Some((1, FormatKind::Ts { .. }))),
        "{:?}",
        reversed.detect(&late)
    );
}

#[test]
fn open_error_ids_are_in_catalog() {
    let errors = [
        OpenError::Empty,
        OpenError::AccessDenied,
        OpenError::NotFound,
        OpenError::Unrecognized,
        OpenError::NoVideo,
        OpenError::Io(IoError::Modified),
        OpenError::Workspace(StoreError::WriterStopped),
        OpenError::Abandoned,
    ];
    let ids: Vec<&str> = errors.iter().map(OpenError::message_id).collect();
    assert_eq!(
        ids,
        [
            "open-empty",
            "open-access-denied",
            "open-not-found",
            "open-unrecognized",
            "open-no-video",
            "open-io",
            "open-workspace",
            "open-abandoned"
        ]
    );
    for id in ids {
        assert!(
            MESSAGES.iter().any(|m| m.id == id),
            "{id} absent de MESSAGES"
        );
    }
    // Présence en fr et en, et variables : `messages::tests::catalog_is_complete`.
}

/// Média lâché sans `close` : sa base disparaît quand même (m11).
#[test]
fn media_dropped_without_close_frees_its_base() {
    let reg = Registry::mvp();
    let ws = workspace();
    for name in ["ts_ref", "es_h264"] {
        let f = open(&reg, &corpus_file(name), &ws).unwrap();
        f.wait_first_frame().unwrap();
        let path = f.store().path().to_owned();
        assert!(path.exists());
        drop(f);
        // `Drop` de TsFile/EsFile annule sans attendre ; le fil d'indexation lâche sa référence
        // à la base en s'arrêtant, puis `Drop` de `Store` la supprime.
        let t0 = Instant::now();
        while path.exists() {
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "{name} : base restée"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(bases(&ws), 0);
}

// ------------------------------------------------------------------ analyse de transport

/// Registre dont les deux greffons sont lancés avec l'indexation (les réglages par défaut les
/// lancent à la demande depuis la Tâche 14, 09 §1).
fn with_index() -> Registry {
    Registry::mvp_with(AnalysisOptions {
        tr: Launch::WithIndex,
        bitrate: Launch::WithIndex,
        ..AnalysisOptions::default()
    })
}

/// Un TS expose son analyse de transport : greffons lancés avec l'indexation, terminée avec
/// elle, états et débits en base.
#[test]
fn ts_media_file_exposes_transport() {
    let reg = with_index();
    let ws = workspace();
    let f = open(&reg, &corpus_file("ts_ref"), &ws).unwrap();
    let t = f.transport().expect("analyse de transport d'un TS");
    wait_complete(f.as_ref());
    assert!(t.wait_idle(Duration::from_secs(60)));
    for kind in [RunKind::Tr, RunKind::Bitrate] {
        let run = t.run(kind).unwrap().expect("analyse d'ouverture");
        assert_eq!(run.status, RunStatus::Complete, "{kind:?}");
    }
    assert!(t.states().unwrap().len() > 1);
    assert!(
        t.bitrate_stats(Duration::from_secs(1))
            .unwrap()
            .total_packets
            > 0
    );
    f.close();
}

/// Les greffons « à la demande » du registre (réglages par défaut depuis la Tâche 14) ne lancent
/// rien à l'ouverture.
#[test]
fn registry_passes_analysis_options_to_ts_reader() {
    let reg = Registry::mvp_with(AnalysisOptions {
        tr: Launch::OnDemand,
        bitrate: Launch::OnDemand,
        ..AnalysisOptions::default()
    });
    assert_eq!(reg.names(), Registry::mvp().names());
    let ws = workspace();
    let f = open(&reg, &corpus_file("ts_ref"), &ws).unwrap();
    let t = f.transport().unwrap();
    wait_complete(f.as_ref());
    assert!(t.wait_idle(Duration::from_secs(60)));
    assert_eq!(t.run(RunKind::Tr).unwrap(), None);
    assert_eq!(t.states().unwrap().len(), 0);
    t.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
    assert!(t.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        t.run(RunKind::Tr).unwrap().unwrap().status,
        RunStatus::Complete
    );
    f.close();
}

/// Réglages par défaut (Tâche 14, `docs/09-mesures-m3.md` §1) : `Registry::mvp()` ouvre un TS
/// du corpus sans lancer ni contrôles ni débits.
#[test]
fn default_registry_opens_ts_without_analysis() {
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &corpus_file("ts_ref"), &ws).unwrap();
    let t = f.transport().unwrap();
    wait_complete(f.as_ref());
    assert!(t.wait_idle(Duration::from_secs(60)));
    assert_eq!(t.run(RunKind::Tr).unwrap(), None);
    assert_eq!(t.run(RunKind::Bitrate).unwrap(), None);
    f.close();
}

/// Un ES brut n'a pas d'analyse de transport.
#[test]
fn raw_es_has_no_transport() {
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &corpus_file("es_h264"), &ws).unwrap();
    assert!(f.transport().is_none());
    f.close();
}

/// `close` arrête aussi l'analyse de transport : analyses d'ouverture et réanalyse en attente de
/// l'index s'arrêtent, et plus rien ne peut être lancé.
#[test]
fn close_cancels_transport_analysis() {
    let reg = with_index();
    let ws = workspace();
    let f = open(&reg, &corpus_file("ts_ref"), &ws).unwrap();
    let t = f.transport().unwrap();
    t.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    f.close();
    assert!(t.wait_idle(Duration::from_secs(10)), "analyse non arrêtée");
    assert!(matches!(
        t.analyze(&[RunKind::Tr], TrConfig::default()),
        Err(AnalyzeError::Store(StoreError::Discarded))
    ));
    drop(f);
    assert_eq!(bases(&ws), 0);
}

/// `syn-events-lost`, émis par les index TS et ES brut, est déclaré une fois, par le découpeur
/// (`ma_es::MESSAGES`), et dans aucun autre catalogue de la chaîne d'ouverture.
#[test]
fn events_lost_is_declared_once() {
    let id = "syn-events-lost";
    assert!(ma_es::MESSAGES.iter().any(|m| m.id == id));
    assert_eq!(ma_es::SYNTAX_EVENTS_LOST.id, id);
    for (crate_name, catalog) in [
        ("ma-ts", ma_ts::MESSAGES),
        ("ma-open", MESSAGES),
        ("ma-store", ma_store::MESSAGES),
        ("ma-tr101290", ma_tr101290::MESSAGES),
        ("ma-bits", ma_bits::rules::MESSAGES),
    ] {
        assert!(
            catalog.iter().all(|m| m.id != id),
            "{id} déclaré aussi par {crate_name}"
        );
    }
}

/// Attend la fin de l'indexation de `f` (sans attendre son fil plus de 30 s).
fn wait_end(f: &dyn MediaFile) -> Result<(), OpenError> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(r) = f.index_end() {
            return r;
        }
        assert!(Instant::now() < deadline, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn index_end_reports_completion_and_cancellation() {
    let ws = workspace();
    let reg = Registry::mvp();
    for name in ["ts_ref", "es_h264"] {
        let f = open(&reg, &corpus_file(name), &ws).unwrap();
        assert!(wait_end(f.as_ref()).is_ok(), "{name}");
        assert!(
            f.progress().complete,
            "{name} : fin Ok avec un index complet"
        );
        f.close();
    }
    for name in ["ts_cbr25", "es_h264"] {
        let f = open(&reg, &corpus_file(name), &ws).unwrap();
        f.wait_first_frame().unwrap();
        f.cancel_index();
        match wait_end(f.as_ref()) {
            // Indexation déjà finie avant l'annulation : rien à signaler.
            Ok(()) => assert!(f.progress().complete, "{name}"),
            Err(e) => assert!(matches!(e, OpenError::Abandoned), "{name} : {e:?}"),
        }
        f.close();
    }
}

/// `ts_ref` suivi de `nulls` paquets nuls : une longueur propre au test, qui lui réserve la
/// retenue de sa passe d'indexation (`ma_ts::test_hooks`). Rend le dossier (à garder) et le
/// chemin.
fn ts_ref_with_nulls(nulls: usize) -> (tempfile::TempDir, PathBuf, u64) {
    let mut data = std::fs::read(corpus_file("ts_ref")).unwrap();
    let mut null = [0xFF_u8; 188];
    null[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
    for _ in 0..nulls {
        data.extend_from_slice(&null);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ts_ref_nulls.ts");
    std::fs::write(&path, &data).unwrap();
    (dir, path, data.len() as u64)
}

/// Index complet, passe pas encore finie (fil retenu après la pose de `complete`) : la fin du
/// fichier est déjà dans la dernière image, sans attendre `index_end`, et le reste après.
#[test]
fn complete_index_puts_the_tail_in_the_last_frame() {
    let (_dir, path, len) = ts_ref_with_nulls(3);
    let hold = ma_ts::test_hooks::hold(len, ma_ts::test_hooks::HoldPoint::AfterComplete);
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &path, &ws).unwrap();
    assert!(
        hold.wait_reached(std::time::Duration::from_secs(60)),
        "passe jamais retenue"
    );
    let p = f.progress();
    assert!(p.complete);
    assert!(f.index_end().is_none(), "passe encore en cours");
    let track = f.videos().into_iter().next().expect("piste");
    let program = track.program.expect("programme");
    let lane = ma_store::ReadLane::Query;
    let tail = p.bytes_total - 188;
    let last = f.source(track.id).expect("source").len() - 1;
    assert_eq!(
        f.locate_frame_on(lane, program, tail).unwrap(),
        FrameAt::Frame(last)
    );
    assert_eq!(f.frame_at(program, tail).unwrap(), Some(last));
    hold.release();
    assert!(wait_end(f.as_ref()).is_ok());
    assert_eq!(
        f.locate_frame_on(lane, program, tail).unwrap(),
        FrameAt::Frame(last)
    );
    f.close();
}

/// Indexation annulée (fil retenu à son premier point de contrôle, annulation demandée pendant
/// la retenue : elle est lue avant tout parcours) : ce qui n'est pas situé ne le sera jamais,
/// aucune position n'est rendue « en attente ».
#[test]
fn cancelled_index_never_leaves_a_position_pending() {
    let (_dir, path, len) = ts_ref_with_nulls(5);
    let hold = ma_ts::test_hooks::hold(len, ma_ts::test_hooks::HoldPoint::FirstCheck);
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &path, &ws).unwrap();
    assert!(
        hold.wait_reached(std::time::Duration::from_secs(60)),
        "passe jamais retenue"
    );
    f.cancel_index();
    hold.release();
    let end = wait_end(f.as_ref());
    assert!(matches!(end, Err(OpenError::Abandoned)), "{end:?}");
    assert!(!f.progress().complete);
    let lane = ma_store::ReadLane::Query;
    for program in [1, 2] {
        for at in (0..len).step_by(188 * 97).chain([len - 188]) {
            let got = f.locate_frame_on(lane, program, at).unwrap();
            assert_eq!(got, FrameAt::None, "programme {program}, position {at}");
            assert_eq!(f.frame_at(program, at).unwrap(), None);
        }
    }
    f.close();
}

/// Passe retenue à mi-fichier, préfixe publié d'office (`HoldPoint::Published`, banc du pont) sur
/// `h264_720p_closed` (GOP fermés de 25 images : le premier est décidé avant la fin du fichier ; une
/// longueur propre au test par des paquets nuls ajoutés) : des images sont publiées, l'index n'est
/// pas complet, et l'annulation seule (sans libération) arrête la passe.
#[test]
fn published_hold_shows_progress_until_cancelled() {
    let mut data = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let mut null = [0xFF_u8; 188];
    null[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
    for _ in 0..3 {
        data.extend_from_slice(&null);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("closed_nulls.ts");
    std::fs::write(&path, &data).unwrap();
    let len = data.len() as u64;
    let hold = ma_ts::test_hooks::hold(len, ma_ts::test_hooks::HoldPoint::Published);
    let reg = Registry::mvp();
    let ws = workspace();
    let f = open(&reg, &path, &ws).unwrap();
    assert!(
        hold.wait_reached(std::time::Duration::from_secs(60)),
        "passe jamais retenue"
    );
    assert!(f.wait_first_frame().is_ok());
    let p = f.progress();
    assert!(!p.complete);
    // Premier GOP (25 images) décidé à la 3e consultation (8 192 paquets), pas à la 2e.
    assert_eq!(p.bytes_done, 2 * ma_ts::PUBLISH_CHECK_PACKETS * 188);
    assert_eq!(p.bytes_total, len);
    let track = f.videos().into_iter().next().expect("piste");
    assert_eq!(f.source(track.id).expect("source").len(), 25);
    assert!(f.index_end().is_none(), "passe retenue");
    f.cancel_index();
    let end = wait_end(f.as_ref());
    assert!(matches!(end, Err(OpenError::Abandoned)), "{end:?}");
    assert!(!f.progress().complete);
    drop(hold);
    f.close();
}
