//! Lecteur HLS (`ma_open::ott`, `Registry::open_variant`) contre le serveur de test local
//! (`ma_testkit::http`) sur des fixtures `ma_testkit::hls` : `ts_ref` découpé en 3 segments par
//! variante, un maître et deux playlists médias. Aucune requête ne sort de la machine.

// Rangs et tailles de tests bornés par construction ; chemins du serveur de test écrits en
// minuscules par la fixture.
#![allow(
    clippy::cast_possible_truncation,
    clippy::assert_is_empty,
    clippy::case_sensitive_file_extension_comparisons,
    clippy::many_single_char_names
)]

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{AlignStatus, Family, Integrity, Param, Severity};
use ma_io::NetErrorKind;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    HLS_READER, MAX_MANIFEST_SEGMENTS, MAX_MEDIA_PLAYLISTS, MAX_SEGMENTS, NetResolver, OttManifest,
    SegmentState, VariantRef, open_manifest,
};
use ma_open::{
    FormatKind, FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry,
    Resolver, VariantInput,
};
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, StoredMessage, Workspace};
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_tr101290::AnalysisOptions;
use ma_ts::StreamKind;

/// Images de `ts_ref` (manifeste du corpus).
const TS_REF_FRAMES: u32 = 100;

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: HlsFixture,
    ws: Arc<Workspace>,
    cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
    registry: Registry,
}

/// Fixture de `spec` servie en HTTP ; registre du MVP avec l'analyse TR 101 290 lancée avec
/// l'indexation (défauts de continuité visibles) et la syntaxe vidéo selon `syntax`.
fn env_with(spec: &HlsSpec, syntax: Launch) -> Env {
    let fx = HlsFixture::build(spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    let registry = Registry::mvp_opts(OpenOptions {
        analysis: AnalysisOptions {
            tr: Launch::WithIndex,
            ..AnalysisOptions::default()
        },
        syntax,
        ..OpenOptions::default()
    });
    Env {
        server,
        fx,
        ws: Arc::new(Workspace::temporary().unwrap()),
        cancel,
        resolver,
        registry,
    }
}

fn env(spec: &HlsSpec) -> Env {
    env_with(spec, Launch::OnDemand)
}

impl Env {
    fn loc(&self, path: &str) -> Location {
        Location::Url(self.server.url(path))
    }

    fn manifest(&self) -> Arc<OttManifest> {
        open_manifest(
            &self.loc(self.fx.master()),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn input(&self) -> VariantInput {
        VariantInput {
            resolver: Arc::clone(&self.resolver),
            cache: self.ws.create_seg_cache().unwrap(),
            cancel: Arc::clone(&self.cancel),
            workspace: Arc::clone(&self.ws),
            reconstructed: None,
            dash_indexes: None,
        }
    }

    fn store(&self) -> Arc<Store> {
        self.ws.create_store(StoreOptions::default()).unwrap()
    }

    fn variant(&self, m: &Arc<OttManifest>, n: u32) -> Box<dyn MediaFile> {
        self.registry
            .open_variant(m, VariantRef::Variant(n), self.input(), self.store())
            .unwrap()
    }

    /// Ouverture par le registre (détection du contenu).
    fn open(&self, path: &str) -> Box<dyn MediaFile> {
        self.registry
            .open(
                self.loc(path),
                Arc::clone(&self.resolver),
                &self.ws,
                StoreOptions::default(),
            )
            .unwrap()
    }

    fn requests_to(&self, suffix: &str) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|(_, p, _)| p.ends_with(suffix))
            .count()
    }
}

/// Fin de l'indexation (au plus 60 s).
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation sans fin"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

fn frames(m: &dyn MediaFile) -> u32 {
    m.source(video(m)).map_or(0, |s| s.len())
}

/// Images publiées de la piste montrée, lues dans l'index (sans source d'AU).
fn published(m: &dyn MediaFile) -> u32 {
    let pid = u16::try_from(video(m)).unwrap();
    m.ts_index()
        .unwrap()
        .with_video(pid, ma_ts::VideoIndex::published)
        .unwrap()
}

/// Offsets (dans la ressource virtuelle) du début de chaque image publiée.
fn frame_offsets(m: &dyn MediaFile) -> Vec<u64> {
    let v = video(m);
    (0..frames(m))
        .map(|i| m.frame_info(v, i).unwrap().unwrap().offset)
        .collect()
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn ids(msgs: &[StoredMessage]) -> Vec<&str> {
    msgs.iter().map(|m| m.id.as_str()).collect()
}

/// Aucun défaut de continuité (indexeur ou TR 101 290 1.4).
fn assert_no_cc_error(msgs: &[StoredMessage]) {
    let cc: Vec<&str> = ids(msgs)
        .into_iter()
        .filter(|id| *id == "ts-cc-gap" || id.starts_with("tr-cc"))
        .collect();
    assert!(cc.is_empty(), "{cc:?}");
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> Option<&'a Param> {
    m.params.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// PID audio du programme de la vidéo.
fn audio_pid(m: &dyn MediaFile) -> u16 {
    let (structure, _) = m.ts_structure().unwrap();
    structure
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .find(|s| matches!(s.kind, StreamKind::Audio(_)))
        .expect("une piste audio")
        .pid
}

fn program(m: &dyn MediaFile) -> u16 {
    m.videos()[0].program.expect("programme de la vidéo")
}

#[ma_trace::covers("HLS.PARSE.01")]
#[test]
fn master_opens_without_indexing() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    let media = env.open(env.fx.master());
    assert_eq!(media.format(), FormatKind::Other(HLS_READER));
    let ott = media.ott().expect("partie OTT");
    assert_eq!(ott.variant, None);
    assert!(ott.table.is_none());
    let m = &ott.manifest;
    assert_eq!(m.variants.len(), 2);
    for (i, v) in m.variants.iter().enumerate() {
        assert_eq!(v.id, i as u32);
        assert_eq!(v.segments, 3);
        assert_eq!(v.resolution, Some((1280, 720)));
        assert_eq!(v.bandwidth, Some(1_000_000 * (i as u64 + 1)));
        assert!((v.duration - 6.0).abs() < 1e-9);
        assert!(v.error.is_none() && !v.live && v.encryption.is_none());
    }
    assert!(!m.live && !m.encrypted);
    assert!(media.videos().is_empty());
    assert_eq!(
        env.requests_to(".ts"),
        0,
        "segment lu à l'ouverture du maître"
    );
    assert_eq!(
        env.requests_to("index.m3u8"),
        4,
        "HEAD puis GET de chaque playlist"
    );
    media.close();
}

#[ma_trace::covers("SEG.TABLE.02")]
#[ma_trace::covers("SEG.TABLE.03")]
#[ma_trace::covers("SEG.DISC.01")]
#[test]
fn variant_opens_like_ts() {
    let mut spec = HlsSpec::new("ts_ref", 2, 3);
    spec.discontinuities.push(2);
    let env = env(&spec);
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let ott = media.ott().unwrap();
    assert_eq!(ott.variant, Some(VariantRef::Variant(0)));
    let table = ott.table.as_ref().unwrap();
    assert_eq!(table.len(), 3);
    assert_eq!(frames(&*media), TS_REF_FRAMES);
    let declared = table
        .rows(0, 3)
        .iter()
        .filter(|r| r.marks.discontinuity)
        .count();
    assert_eq!(declared, 1);
    let v = u16::try_from(video(&*media)).unwrap();
    let index = media.ts_index().unwrap();
    assert_eq!(index.segments(v).len(), 1 + declared, "segments de PTS");
    assert_eq!(
        index.epochs(program(&*media)).len(),
        1 + declared,
        "époques"
    );
    let audio = media
        .store()
        .track_segments(u32::from(audio_pid(&*media)))
        .unwrap();
    assert_eq!(audio.len(), 1 + declared, "segments de l'audio");
    // Chaque image se rattache au segment qui contient son 1er octet (SEG.TABLE.03).
    let rows = table.rows(0, 3);
    for off in frame_offsets(&*media) {
        let k = table.locate(off).unwrap() as usize;
        assert!(rows[k].virt.contains(&off));
    }
    assert_no_cc_error(&messages(&*media));
    media.close();
}

#[ma_trace::covers("HLS.PARSE.02")]
#[test]
fn media_playlist_auto_analyzed() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    let media = env.open(&env.fx.media(0));
    let ott = media.ott().unwrap();
    assert_eq!(ott.variant, Some(VariantRef::Variant(0)));
    assert!(ott.manifest.is_media_playlist());
    assert_eq!(ott.manifest.variants.len(), 1);
    assert_eq!(ott.table.as_ref().unwrap().len(), 3);
    wait_end(&*media).unwrap();
    assert_eq!(frames(&*media), TS_REF_FRAMES);
    media.close();
}

/// Un maître à une seule variante vidéo ouvre aussitôt sa variante (analyse d'office).
#[test]
fn single_video_variant_master_auto_analyzed() {
    let env = env(&HlsSpec::new("ts_ref", 1, 3));
    let media = env.open(env.fx.master());
    let ott = media.ott().unwrap();
    assert_eq!(ott.variant, Some(VariantRef::Variant(0)));
    assert!(!ott.manifest.is_media_playlist());
    wait_end(&*media).unwrap();
    assert_eq!(frames(&*media), TS_REF_FRAMES);
    media.close();
}

#[test]
fn variant_never_rereads_playlist() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    let m = env.manifest();
    let before = env.server.requests().len();
    let media = env.variant(&m, 1);
    wait_end(&*media).unwrap();
    let after = env.server.requests();
    let playlists: Vec<_> = after[before..]
        .iter()
        .filter(|(_, p, _)| p.ends_with(".m3u8"))
        .collect();
    assert!(playlists.is_empty(), "{playlists:?}");
    assert!(after[before..].iter().any(|(_, p, _)| p.ends_with(".ts")));
    media.close();
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn segment_lost_during_index_continues() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    // Dimensionné par `HEAD`, puis 404 à la lecture (une seule requête `GET`, Tâche 7).
    env.server.fault(
        &format!("/{}", env.fx.segment(0, 1)),
        Fault::OnGet(Box::new(Fault::NotFound)),
    );
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let table = Arc::clone(media.ott().unwrap().table.as_ref().unwrap());
    let rows = table.rows(0, 3);
    assert!(!rows[1].virt.is_empty(), "segment 1 dimensionné");
    assert_eq!(
        rows[1].state,
        SegmentState::Missing {
            kind: NetErrorKind::Status(404)
        }
    );
    assert!(rows[2].marks.after_missing);
    let offsets = frame_offsets(&*media);
    let count_in = |k: usize| offsets.iter().filter(|o| rows[k].virt.contains(o)).count();
    assert!(count_in(0) > 0 && count_in(2) > 0, "{offsets:?}");
    assert_eq!(count_in(1), 0);
    let epochs = media.ts_index().unwrap().epochs(program(&*media));
    assert!(
        epochs.iter().any(|e| e.first_offset == rows[2].virt.start),
        "{epochs:?}"
    );
    let msgs = messages(&*media);
    let lost: Vec<_> = msgs.iter().filter(|m| m.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(lost[0], "segment"), Some(&Param::UInt(1)));
    assert_eq!(param(lost[0], "status"), Some(&Param::UInt(404)));
    assert!(matches!(param(lost[0], "uri"), Some(Param::Text(u)) if u.ends_with("v0/seg1.ts")));
    assert_no_cc_error(&msgs);
    media.close();
}

/// Segment perdu pendant la lecture, le suivant commençant au milieu d'un PES vidéo : toutes les
/// images indexées se lisent et le contrôle de syntaxe va jusqu'au bout.
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn images_and_syntax_check_survive_a_lost_segment() {
    let spec = HlsSpec::new("ts_ref", 1, 4);
    let video = |p: &[u8]| (u16::from(p[1] & 0x1F) << 8) | u16::from(p[2]);
    let pid = {
        let env = env(&spec);
        let m = env.manifest();
        let media = env.variant(&m, 0);
        wait_end(&*media).unwrap();
        let v = media.videos()[0].id;
        media.close();
        u16::try_from(v).unwrap()
    };
    let env = env(&spec);
    let path = env.fx.dir().join(env.fx.segment(0, 2));
    let mut seg = std::fs::read(&path).unwrap();
    let at = seg
        .chunks(188)
        .position(|p| video(p) == pid && p[1] & 0x40 != 0)
        .unwrap();
    // 1er paquet (en-tête PES) ôté.
    seg.drain(at * 188..(at + 1) * 188);
    std::fs::write(&path, seg).unwrap();
    env.server.fault(
        &format!("/{}", env.fx.segment(0, 1)),
        Fault::OnGet(Box::new(Fault::NotFound)),
    );
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let v = media.videos()[0].id;
    let src = media.source(v).unwrap();
    let mut buf = Vec::new();
    let damaged = (0..src.len())
        .filter(|&i| {
            src.read_au(i, &mut buf)
                .unwrap_or_else(|e| panic!("image {i} : {e:?}"));
            media.frame_info(v, i).unwrap().unwrap().damaged
        })
        .count();
    assert_eq!(damaged, 1);
    let check = media.syntax_analysis().unwrap();
    check.check().unwrap();
    let end = check.wait(Duration::from_secs(60));
    assert_eq!(
        end,
        Some(ma_store::RunStatus::Complete),
        "{:?}",
        check.failure()
    );
    media.close();
}

/// Segment perdu pendant la lecture de la tête de la variante (`SEG.MISSING.01`, anti-but :
/// jamais toute la variante refusée) : `lost` répond au `HEAD` du dimensionnement puis échoue
/// au `GET` ; la variante s'ouvre et s'indexe à partir du segment lisible suivant.
fn probe_survives_lost_segment(segments: usize, lost: usize) {
    let env = env(&HlsSpec::new("ts_ref", 1, segments));
    env.server.fault(
        &format!("/{}", env.fx.segment(0, lost)),
        Fault::OnGet(Box::new(Fault::NotFound)),
    );
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let table = Arc::clone(media.ott().unwrap().table.as_ref().unwrap());
    let rows = table.rows(0, u32::try_from(segments).unwrap());
    assert_eq!(
        rows[lost].state,
        SegmentState::Missing {
            kind: NetErrorKind::Status(404)
        }
    );
    let offsets = frame_offsets(&*media);
    assert!(!offsets.is_empty());
    assert!(!offsets.iter().any(|o| rows[lost].virt.contains(o)));
    let msgs = messages(&*media);
    let lost_msgs: Vec<_> = msgs.iter().filter(|m| m.id == "ott-segment-lost").collect();
    assert_eq!(lost_msgs.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(
        param(lost_msgs[0], "segment"),
        Some(&Param::UInt(lost as u64))
    );
    media.close();
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn first_segment_lost_at_probe_opens_variant() {
    probe_survives_lost_segment(3, 0);
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn small_first_segment_then_lost_opens_variant() {
    // 16 segments de `ts_ref` : chacun sous les 64 Kio de la tête minimale, qui s'étendait
    // au segment 1 perdu.
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 16));
    assert!(
        fx.segment_sizes(0)[0] < 64 << 10,
        "{:?}",
        fx.segment_sizes(0)
    );
    drop(fx);
    probe_survives_lost_segment(16, 1);
}

#[ma_trace::covers("HLS.ENC.01")]
#[test]
fn sample_aes_no_syntax() {
    let mut spec = HlsSpec::new("ts_ref", 2, 3);
    spec.variants[0].key = Some(HlsKeySpec {
        method: "SAMPLE-AES".into(),
        keyformat: None,
    });
    // Syntaxe contrôlée avec l'indexation : refusée pour la seule variante chiffrée.
    let env = env_with(&spec, Launch::WithIndex);
    let m = env.manifest();
    assert!(m.encrypted);
    assert_eq!(
        m.variants[0].encryption.as_ref().map(|k| k.method.as_str()),
        Some("SAMPLE-AES")
    );
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    // Indexée (images publiées), jamais décodée : aucune source d'AU.
    assert_eq!(published(&*media), TS_REF_FRAMES);
    assert!(media.source(video(&*media)).is_none());
    let msgs = messages(&*media);
    assert!(
        msgs.iter().all(|m| m.family != Family::Syntax),
        "{:?}",
        ids(&msgs)
    );
    assert!(ids(&msgs).contains(&"ott-encrypted-no-decode"));
    assert!(media.syntax_analysis().is_none());
    assert!(media.syntax(video(&*media)).is_none());
    media.close();
}

/// Playlist média SAMPLE-AES locale ouverte par le registre (analyse d'office, chemin de
/// l'ouverture d'un fichier) : indexée, jamais décodée.
#[ma_trace::covers("HLS.ENC.01")]
#[test]
fn local_sample_aes_media_playlist_never_decoded() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].key = Some(HlsKeySpec {
        method: "SAMPLE-AES".into(),
        keyformat: None,
    });
    let fx = HlsFixture::build(&spec);
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open(
            Location::File(fx.dir().join(fx.media(0))),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    assert_eq!(media.ott().unwrap().variant, Some(VariantRef::Variant(0)));
    wait_end(&*media).unwrap();
    assert_eq!(published(&*media), TS_REF_FRAMES);
    assert!(media.videos().iter().all(|v| media.source(v.id).is_none()));
    assert!(ids(&messages(&*media)).contains(&"ott-encrypted-no-decode"));
    media.close();
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn cancel_token_closes_variant_under_500ms() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    let seg2 = format!("/{}", env.fx.segment(0, 2));
    env.server
        .fault(&seg2, Fault::OnGet(Box::new(Fault::Stall)));
    let m = env.manifest();
    let media = env.variant(&m, 0);
    let t0 = Instant::now();
    while !env
        .server
        .requests()
        .iter()
        .any(|(meth, p, _)| meth == "GET" && *p == seg2)
    {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "segment 2 jamais lu"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        media.index_end().is_none(),
        "indexation finie malgré le serveur figé"
    );
    env.cancel.store(true, Ordering::SeqCst);
    let raised = Instant::now();
    let end = loop {
        if let Some(end) = media.index_end() {
            break end;
        }
        assert!(
            raised.elapsed() < Duration::from_secs(10),
            "indexation non arrêtée"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    let took = raised.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert!(matches!(end, Err(OpenError::Abandoned)), "{end:?}");
    media.close();
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn missing_segment_does_not_fail_variant() {
    let mut spec = HlsSpec::new("ts_ref", 2, 3);
    spec.removed.push((0, 1));
    let env = env(&spec);
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let table = Arc::clone(media.ott().unwrap().table.as_ref().unwrap());
    let rows = table.rows(0, 3);
    assert!(rows[1].virt.is_empty(), "segment absent sans octet");
    assert!(matches!(rows[1].state, SegmentState::Missing { .. }));
    let offsets = frame_offsets(&*media);
    let count_in = |k: usize| offsets.iter().filter(|o| rows[k].virt.contains(o)).count();
    assert!(count_in(0) > 0 && count_in(2) > 0, "{offsets:?}");
    let msgs = messages(&*media);
    let lost: Vec<_> = msgs.iter().filter(|m| m.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(lost[0], "segment"), Some(&Param::UInt(1)));
    assert_no_cc_error(&msgs);
    // La jonction n'ajoute ni image perdue ni message : la ligne « absent » dit déjà ce qui manque.
    assert_eq!(offsets.len(), count_in(0) + count_in(2));
    let v = media.videos()[0].id;
    let whole = |i: u32| media.frame_info(v, i).unwrap().unwrap().integrity == Integrity::Whole;
    assert!((0..frames(&*media)).all(whole));
    let pictures = msgs.iter().filter(|m| m.id.starts_with("ts-picture"));
    assert_eq!(pictures.count(), 0, "{:?}", ids(&msgs));
    media.close();
}

#[test]
fn unreachable_media_playlist_in_master() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    env.server
        .fault(&format!("/{}", env.fx.media(1)), Fault::NotFound);
    let m = env.manifest();
    assert_eq!(m.variants[1].error, Some(NetErrorKind::Status(404)));
    assert_eq!(m.variants[1].segments, 0);
    assert!(m.variants[0].error.is_none());
    // Dit au rapport (z2-I2).
    let msgs = m.finding_messages();
    let found: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "hls-playlist-unreachable")
        .collect();
    assert_eq!(found.len(), 1, "{msgs:?}");
    assert_eq!(found[0].severity, Severity::Error);
    assert!(found[0].params.contains(&("variant", Param::UInt(1))));
    assert!(found[0].params.contains(&("status", Param::UInt(404))));
    let err = env
        .registry
        .open_variant(&m, VariantRef::Variant(1), env.input(), env.store())
        .err()
        .unwrap();
    assert!(matches!(err, OpenError::Io(_)), "{err:?}");
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    assert_eq!(frames(&*media), TS_REF_FRAMES);
    media.close();
}

/// Playlist du rendu audio injoignable : un lecteur n'aurait pas de son (z2-I2).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn unreachable_rendition_playlist_is_reported() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.audio_rendition = Some("fr".into());
    let env = env(&spec);
    env.server.fault("a/index.m3u8", Fault::NotFound);
    let m = env.manifest();
    assert_eq!(m.renditions[0].error, Some(NetErrorKind::Status(404)));
    let msgs = m.finding_messages();
    let found: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "hls-playlist-unreachable")
        .collect();
    assert_eq!(found.len(), 1, "{msgs:?}");
    assert!(
        found[0]
            .params
            .contains(&("playlist", Param::Text("rendition:0".into())))
    );
}

/// `ott-segment-lost` cite le numéro de séquence, comme le contrôle, et la ligne de la table
/// (T-I3).
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn lost_segment_is_named_by_its_sequence_number() {
    let mut spec = HlsSpec::new("ts_ref", 1, 4);
    spec.window = Some((1, 3));
    spec.removed.push((0, 2));
    let env = env(&spec);
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let msgs = messages(&*media);
    let lost: Vec<_> = msgs.iter().filter(|m| m.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(lost[0], "segment"), Some(&Param::UInt(1)));
    assert_eq!(param(lost[0], "number"), Some(&Param::UInt(2)));
    media.close();
}

/// Segment `EXT-X-GAP` : ligne absente déclarée, sans requête ni erreur, discontinuité après
/// (z2-I6).
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn declared_gap_opens_without_error() {
    let mut spec = HlsSpec::new("ts_ref", 1, 4);
    spec.tags.push((1, "#EXT-X-GAP".into()));
    let env = env(&spec);
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    let table = media.ott().unwrap().table.clone().unwrap();
    let rows = table.rows(0, 10);
    assert_eq!(
        rows.iter().map(|r| r.gap).collect::<Vec<_>>(),
        [false, true, false, false]
    );
    assert!(rows[1].virt.is_empty());
    assert!(rows[2].marks.after_missing);
    let msgs = messages(&*media);
    assert!(
        !msgs.iter().any(|m| m.severity == Severity::Error),
        "{:?}",
        ids(&msgs)
    );
    let gap = format!("/{}", env.fx.segment(0, 1));
    assert!(env.server.requests().iter().all(|(_, p, _)| *p != gap));
    media.close();
}

/// Init employé seulement par des segments `EXT-X-GAP` : pas demandé à l'ouverture (relecture du
/// lot 2, I2).
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn init_of_declared_gaps_is_not_requested() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.map_change_at = Some(3);
    spec.tags = vec![(3, "#EXT-X-GAP".into()), (4, "#EXT-X-GAP".into())];
    let env = env(&spec);
    let m = env.manifest();
    let media = env.variant(&m, 0);
    wait_end(&*media).unwrap();
    assert_eq!(env.requests_to(&env.fx.init(0, 1)), 0);
    let msgs = messages(&*media);
    assert!(
        !msgs.iter().any(|m| m.severity == Severity::Error),
        "{:?}",
        ids(&msgs)
    );
    media.close();
}

/// Segment reconstitué, hors de la playlist, disparu avant l'ouverture : une information
/// (relecture du lot 2, m3).
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn lost_reconstructed_segment_is_only_information() {
    let mut spec = HlsSpec::new("ts_ref", 1, 5);
    spec.live = true;
    spec.window = Some((2, 4));
    let env = env(&spec);
    let m = env.manifest();
    let mut found = None;
    ma_open::ott::ManifestControl::run(
        &m,
        &ma_open::ott::ControlOptions {
            reconstruct_live: true,
            ..Default::default()
        },
        &env.resolver,
        &AtomicBool::new(false),
        &mut |e| {
            if let ma_open::ott::ControlEvent::Reconstructed { result, .. } = e {
                found = Some(result);
            }
        },
    );
    assert_eq!(found.as_ref().unwrap().before.len(), 2);
    env.server.fault(&env.fx.segment(0, 1), Fault::NotFound);
    let input = VariantInput {
        reconstructed: found,
        ..env.input()
    };
    let media = env
        .registry
        .open_variant(&m, VariantRef::Variant(0), input, env.store())
        .unwrap();
    wait_end(&*media).unwrap();
    let msgs = messages(&*media);
    let lost: Vec<_> = msgs.iter().filter(|m| m.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(lost[0].severity, Severity::Info);
    media.close();
}

#[ma_trace::covers("HLS.ENC.01")]
#[test]
fn aes128_variant_not_indexed() {
    let mut spec = HlsSpec::new("ts_ref", 2, 3);
    spec.variants[0].key = Some(HlsKeySpec {
        method: "AES-128".into(),
        keyformat: None,
    });
    let env = env(&spec);
    let m = env.manifest();
    let media = env.variant(&m, 0);
    let ott = media.ott().unwrap();
    assert_eq!(ott.variant, Some(VariantRef::Variant(0)));
    assert_eq!(ott.table.as_ref().unwrap().len(), 3);
    assert!(media.videos().is_empty());
    assert!(matches!(media.index_end(), Some(Ok(()))));
    let msgs = messages(&*media);
    assert!(
        ids(&msgs).contains(&"ott-encrypted-not-indexed"),
        "{:?}",
        ids(&msgs)
    );
    // Dimensionné (`HEAD`), jamais lu : aucun octet chiffré n'est demandé.
    let gets = env
        .server
        .requests()
        .iter()
        .filter(|(meth, p, _)| meth == "GET" && p.ends_with(".ts"))
        .count();
    assert_eq!(gets, 0);
    media.close();
}

/// Clé `NONE`, puis clé à attribut trop long (`KEYFORMAT` de 2 Kio, ou `METHOD` inconnu de 2 Kio) :
/// clé gardée, attribut ignoré. Les segments suivants restent chiffrés (`AES-128`, ou méthode
/// inconnue bornée `unknown`) : la variante n'est jamais décodée, aucun octet n'est lu.
#[ma_trace::covers("HLS.ENC.01")]
#[test]
fn over_long_key_attribute_keeps_segments_encrypted() {
    let long = "x".repeat(2 << 10);
    for (key, method) in [
        (
            format!("#EXT-X-KEY:METHOD=AES-128,URI=\"../key.bin\",KEYFORMAT=\"{long}\""),
            "AES-128",
        ),
        (
            format!("#EXT-X-KEY:METHOD={long},URI=\"../key.bin\""),
            "unknown",
        ),
    ] {
        let mut spec = HlsSpec::new("ts_ref", 1, 3);
        spec.tags = vec![(0, "#EXT-X-KEY:METHOD=NONE".into()), (1, key)];
        let env = env(&spec);
        let m = env.manifest();
        let enc = m.variants[0].encryption.as_ref().expect("chiffrée");
        assert_eq!(enc.method, method);
        assert_eq!(enc.keyformat, None);
        let media = env.variant(&m, 0);
        assert!(media.videos().is_empty(), "{method}");
        assert!(matches!(media.index_end(), Some(Ok(()))));
        let msgs = messages(&*media);
        assert!(
            ids(&msgs).contains(&"ott-encrypted-not-indexed"),
            "{method} : {:?}",
            ids(&msgs)
        );
        let gets = env
            .server
            .requests()
            .iter()
            .filter(|(meth, p, _)| meth == "GET" && p.ends_with(".ts"))
            .count();
        assert_eq!(gets, 0, "{method}");
        media.close();
    }
}

#[ma_trace::covers("PERF.OTT.OPEN.01")]
#[test]
fn long_vod_opens_fast() {
    const VARIANTS: usize = 5;
    const SEGMENTS: usize = 1_800;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("seg.ts"), [0x47u8; 188 * 10]).unwrap();
    let mut master = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
    for v in 0..VARIANTS {
        let _ = write!(
            master,
            "#EXT-X-STREAM-INF:BANDWIDTH={},RESOLUTION=1280x720\nv{v}.m3u8\n",
            1_000_000 * (v + 1)
        );
        let mut media = String::from(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-PLAYLIST-TYPE:VOD\n",
        );
        for _ in 0..SEGMENTS {
            media.push_str("#EXTINF:6.000,\n/seg.ts\n");
        }
        media.push_str("#EXT-X-ENDLIST\n");
        std::fs::write(dir.path().join(format!("v{v}.m3u8")), media).unwrap();
    }
    std::fs::write(dir.path().join("master.m3u8"), master).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/master.m3u8", Fault::Latency(Duration::from_millis(1)));
    for v in 0..VARIANTS {
        server.fault(
            &format!("/v{v}.m3u8"),
            Fault::Latency(Duration::from_millis(1)),
        );
    }
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    let t0 = Instant::now();
    let m = open_manifest(
        &Location::Url(server.url("/master.m3u8")),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let took = t0.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(m.variants.len(), VARIANTS);
    assert!(m.variants.iter().all(|v| v.segments as usize == SEGMENTS));
    assert!(
        m.variants
            .iter()
            .all(|v| (v.duration - 6.0 * f64::from(u32::try_from(SEGMENTS).unwrap())).abs() < 1e-6)
    );
    let segs = server
        .requests()
        .iter()
        .filter(|(_, p, _)| p == "/seg.ts")
        .count();
    assert_eq!(segs, 0, "segment téléchargé à l'ouverture du manifeste");
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn workspace_full_stops_index() {
    // `ts_tr` (500 images). Borne minuscule dès l'ouverture : la base seule la dépasse, le cache
    // refuse tout segment ; la borne est contrôlée dès la 1re image publiée.
    let env = env(&HlsSpec::new("ts_tr", 1, 3));
    let m = env.manifest();
    let input = env.input();
    let store = env.store();
    env.ws.set_max_bytes(Some(1));
    let media = env
        .registry
        .open_variant(&m, VariantRef::Variant(0), input, store)
        .unwrap();
    let end = wait_end(&*media);
    assert!(matches!(end, Err(OpenError::WorkspaceFull)), "{end:?}");
    assert!(!media.progress().complete);
    let n = frames(&*media);
    assert!(n > 0 && n < 500, "{n}");
    let v = video(&*media);
    let mut buf = Vec::new();
    media.source(v).unwrap().read_au(0, &mut buf).unwrap();
    assert!(!buf.is_empty());
    let msgs = messages(&*media);
    // Journal `-wal` tronqué à l'arrêt comme à la fin (transmission de la Tâche 5), ou remis à
    // plus tard si un lecteur tenait un instantané.
    let stats = media.store().writer_stats();
    assert!(
        stats.wal_truncations + stats.wal_truncations_deferred > 0,
        "{stats:?}"
    );
    let ids = ids(&msgs);
    assert!(ids.contains(&"store-workspace-full"), "{ids:?}");
    assert!(ids.contains(&"store-cache-full"), "{ids:?}");
    // Horizons figés à l'arrêt : plus rien ne bouge (comme `stopped_index_freezes_track_horizons`
    // de M8-0). Une piste au-delà de son horizon est `Partial`, jamais `Complete` ; une piste
    // `Complete` rend les unités de l'index complet du même contenu.
    let audio = audio_pid(&*media);
    media.store().flush().unwrap();
    let horizon = media.store().unit_horizon(u32::from(audio));
    std::thread::sleep(Duration::from_millis(100));
    media.store().flush().unwrap();
    assert_eq!(
        horizon,
        media.store().unit_horizon(u32::from(audio)),
        "horizon qui bouge"
    );
    let full = full_index("ts_tr");
    let (mut beyond, mut complete) = (0, 0);
    for pres in 0..n {
        let al = media.alignment(v, pres).unwrap();
        let fin = full.alignment(v, pres).unwrap();
        let t = al
            .tracks
            .iter()
            .find(|t| t.pid == u32::from(audio))
            .unwrap();
        let covered = horizon.is_some_and(|h| h.seg > 0 || h.time >= al.time + al.duration);
        if !covered {
            assert_eq!(t.status, AlignStatus::Partial, "image {pres} {t:?}");
            beyond += 1;
        } else if t.status == AlignStatus::Complete {
            let f = fin
                .tracks
                .iter()
                .find(|t| t.pid == u32::from(audio))
                .unwrap();
            assert_eq!(t.units, f.units, "image {pres}");
            complete += 1;
        }
    }
    // `beyond` reste nul ici : dans `ts_tr` (comme `h264_720p_closed`, `tr_cc`), l'audio est
    // multiplexé en avance sur la vidéo, et l'arrêt à la 1re image publiée laisse toute image
    // publiée sous l'horizon audio ; la branche `Partial` est couverte par M8-0
    // (`stopped_index_freezes_track_horizons`, `ts_tracks`, trop court pour être arrêté ici).
    assert!(complete > 0, "{beyond} {complete}");
    media.close();
    full.close();
}

/// Index complet du fichier `name` du corpus (ouvert en local par le registre du MVP).
fn full_index(name: &str) -> Box<dyn MediaFile> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open(
            Location::File(ma_testkit::corpus_file(name)),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    wait_end(&*media).unwrap();
    media
}

/// Variante refusée au-delà de `MAX_SEGMENTS` : le refus arrive au rapport
/// (`ott-too-many-segments`, transmission de la Tâche 7), sans aucune requête.
#[test]
fn too_many_segments_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for _ in 0..=MAX_SEGMENTS {
        text.push_str("#EXTINF:1,\ns.ts\n");
    }
    text.push_str("#EXT-X-ENDLIST\n");
    let path = dir.path().join("index.m3u8");
    std::fs::write(&path, text).unwrap();
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_manifest(&Location::File(path), &resolver, &AtomicBool::new(false)).unwrap();
    assert_eq!(m.variants[0].segments, MAX_SEGMENTS + 1);
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open_variant(
            &m,
            VariantRef::Variant(0),
            VariantInput {
                resolver,
                cache: ws.create_seg_cache().unwrap(),
                cancel: Arc::new(AtomicBool::new(false)),
                workspace: Arc::clone(&ws),
                reconstructed: None,
                dash_indexes: None,
            },
            ws.create_store(StoreOptions::default()).unwrap(),
        )
        .unwrap();
    assert!(media.ott().unwrap().table.is_none());
    let msgs = messages(&*media);
    let refused: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "ott-too-many-segments")
        .collect();
    assert_eq!(refused.len(), 1);
    assert_eq!(
        param(refused[0], "count"),
        Some(&Param::UInt(u64::from(MAX_SEGMENTS) + 1))
    );
    media.close();
}

/// Maître de `uris.len()` variantes écrit dans `dir` (`master.m3u8`).
fn write_master(dir: &std::path::Path, uris: &[String]) -> std::path::PathBuf {
    let mut master = String::from("#EXTM3U\n");
    for (i, u) in uris.iter().enumerate() {
        let _ = write!(
            master,
            "#EXT-X-STREAM-INF:BANDWIDTH={},RESOLUTION=1280x720\n{u}\n",
            100_000 + i
        );
    }
    let path = dir.join("master.m3u8");
    std::fs::write(&path, master).unwrap();
    path
}

/// Playlist média de `n` segments.
fn media_text(n: usize) -> String {
    let mut t = String::with_capacity(n * 16 + 64);
    t.push_str("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for _ in 0..n {
        t.push_str("#EXTINF:1,\ns.ts\n");
    }
    t.push_str("#EXT-X-ENDLIST\n");
    t
}

fn budget_messages(m: &OttManifest) -> Vec<ma_core::Message> {
    m.finding_messages()
        .into_iter()
        .filter(|m| m.id == "ott-manifest-budget")
        .collect()
}

/// Ruling 14 : au plus `MAX_MEDIA_PLAYLISTS` playlists médias lues par manifeste ; les
/// variantes restantes valent `TooLarge`, un seul message au rapport.
#[test]
fn manifest_reads_at_most_max_media_playlists() {
    let dir = tempfile::tempdir().unwrap();
    let total = MAX_MEDIA_PLAYLISTS + 44;
    let uris: Vec<String> = (0..total).map(|i| format!("v{i}.m3u8")).collect();
    for u in &uris {
        std::fs::write(dir.path().join(u), media_text(2)).unwrap();
    }
    let path = write_master(dir.path(), &uris);
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_manifest(&Location::File(path), &resolver, &AtomicBool::new(false)).unwrap();
    let read = m.variants.iter().filter(|v| v.error.is_none()).count();
    let refused = m
        .variants
        .iter()
        .filter(|v| v.error == Some(NetErrorKind::TooLarge))
        .count();
    assert_eq!((read, refused), (MAX_MEDIA_PLAYLISTS, 44));
    // Un seul message : les playlists non lues ne sont pas dites injoignables une à une.
    let all = m.finding_messages();
    assert!(!all.iter().any(|m| m.id == "hls-playlist-unreachable"));
    let msgs = budget_messages(&m);
    assert_eq!(msgs.len(), 1);
    assert!(
        msgs[0]
            .params
            .iter()
            .any(|(k, v)| *k == "skipped" && *v == Param::UInt(44)),
        "{:?}",
        msgs[0].params
    );
}

/// Ruling 14 : segments cumulés bornés (`MAX_MANIFEST_SEGMENTS`) : la playlist qui dépasse et
/// les suivantes ne sont pas retenues.
#[test]
fn manifest_segment_budget() {
    let dir = tempfile::tempdir().unwrap();
    let per = usize::try_from(MAX_MANIFEST_SEGMENTS / 4).unwrap() + 1;
    let uris: Vec<String> = (0..6).map(|i| format!("v{i}.m3u8")).collect();
    let text = media_text(per);
    for u in &uris {
        std::fs::write(dir.path().join(u), &text).unwrap();
    }
    let path = write_master(dir.path(), &uris);
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_manifest(&Location::File(path), &resolver, &AtomicBool::new(false)).unwrap();
    let read: u64 = m
        .variants
        .iter()
        .filter(|v| v.error.is_none())
        .map(|v| u64::from(v.segments))
        .sum();
    assert!(read <= MAX_MANIFEST_SEGMENTS, "{read}");
    let refused = m
        .variants
        .iter()
        .filter(|v| v.error == Some(NetErrorKind::TooLarge))
        .count();
    assert_eq!(refused, 3);
    assert_eq!(budget_messages(&m).len(), 1);
}

/// Ruling 14 : une URL répétée par plusieurs variantes n'est lue qu'une fois, sans compter
/// dans le budget.
#[test]
fn repeated_playlist_url_fetched_once() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("same.m3u8"), media_text(3)).unwrap();
    let uris = vec!["same.m3u8".to_string(); MAX_MEDIA_PLAYLISTS + 10];
    write_master(dir.path(), &uris);
    let server = TestServer::start(dir.path().to_path_buf());
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    let m = open_manifest(
        &Location::Url(server.url("/master.m3u8")),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(m.variants.len(), MAX_MEDIA_PLAYLISTS + 10);
    assert!(
        m.variants
            .iter()
            .all(|v| v.error.is_none() && v.segments == 3)
    );
    assert!(budget_messages(&m).is_empty());
    let gets = server
        .requests()
        .iter()
        .filter(|(m, p, _)| m == "GET" && p == "/same.m3u8")
        .count();
    assert_eq!(gets, 1);
}

/// Rendu audio séparé (`EXT-X-MEDIA`) : ouvert sans indexation, table des segments présente,
/// aucune image, message `ott-audio-rendition-m9` (analyse audio en M9).
#[test]
fn separate_audio_rendition_has_table_and_no_frames() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.audio_rendition = Some("Français".into());
    let env = env(&spec);
    let m = env.manifest();
    assert_eq!(m.renditions.len(), 1);
    assert_eq!(m.renditions[0].kind, ma_open::ott::RenditionKind::Audio);
    assert_eq!(m.renditions[0].name, "Français");
    let media = env
        .registry
        .open_variant(&m, VariantRef::Rendition(0), env.input(), env.store())
        .unwrap();
    let ott = media.ott().unwrap();
    assert_eq!(ott.variant, Some(VariantRef::Rendition(0)));
    assert_eq!(ott.table.as_ref().unwrap().len(), 3);
    assert!(media.videos().is_empty());
    assert!(matches!(media.index_end(), Some(Ok(()))));
    let msgs = messages(&*media);
    let m9: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "ott-audio-rendition-m9")
        .collect();
    assert_eq!(m9.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(m9[0], "name"), Some(&Param::Text("Français".into())));
    media.close();
}

/// Revue finale de M8a (I1, Ruling 36) : les URI relatives se résolvent contre l'URL finale,
/// après redirection, du maître, des playlists médias et donc des segments (RFC 3986 §5.1.3).
/// Le maître `/master.m3u8` redirige vers `/cdn/master.m3u8` ; la playlist de la variante 1
/// (`/cdn/v1/index.m3u8`) redirige vers `/cdn/node/v1/index.m3u8`, seul dossier où ses segments
/// existent. Par le registre (source déjà ouverte) et par `open_manifest`.
#[ma_trace::covers("NET.HTTP.03")]
#[test]
fn relative_uris_resolve_against_the_final_url() {
    let env = env(&HlsSpec::new("ts_ref", 2, 3));
    let root = env.fx.dir();
    std::fs::create_dir_all(root.join("cdn/node")).unwrap();
    std::fs::rename(root.join("master.m3u8"), root.join("cdn/master.m3u8")).unwrap();
    std::fs::rename(root.join("v0"), root.join("cdn/v0")).unwrap();
    std::fs::rename(root.join("v1"), root.join("cdn/node/v1")).unwrap();
    env.server
        .fault("/master.m3u8", Fault::Redirect("/cdn/master.m3u8".into()));
    env.server.fault(
        "/cdn/v1/index.m3u8",
        Fault::Redirect("/cdn/node/v1/index.m3u8".into()),
    );
    let by_registry = env.open(env.fx.master());
    let m = Arc::clone(&by_registry.ott().expect("partie OTT").manifest);
    for m in [m, env.manifest()] {
        for v in &m.variants {
            assert!(v.error.is_none(), "variante {} : {:?}", v.id, v.error);
            assert_eq!(v.segments, 3);
        }
        let media = env.variant(&m, 1);
        wait_end(&*media).unwrap();
        assert_eq!(frames(&*media), TS_REF_FRAMES);
        let table = Arc::clone(media.ott().unwrap().table.as_ref().unwrap());
        for row in table.rows(0, 3) {
            assert!(
                !matches!(row.state, SegmentState::Missing { .. }),
                "{:?}",
                row.state
            );
        }
        media.close();
        // `close` lève le jeton partagé par le résolveur et la variante suivante.
        env.cancel.store(false, Ordering::SeqCst);
    }
    by_registry.close();
    // Aucune requête vers l'ancienne base (segments ou playlists sous `/v…` ou `/cdn/v1/seg`).
    let wrong: Vec<String> = env
        .server
        .requests()
        .into_iter()
        .map(|(_, p, _)| p)
        .filter(|p| p.starts_with("/v") || p.starts_with("/cdn/v1/seg"))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Ruling 36 : la règle d'origine vaut pour l'URL finale ; une redirection vers un schéma non
/// web (`file:`) reste refusée, sans rien lire du disque.
#[test]
fn redirect_to_a_file_url_is_refused() {
    let env = env(&HlsSpec::new("ts_ref", 1, 3));
    let target = env.fx.dir().join("master.m3u8");
    env.server.fault(
        "/entry.m3u8",
        Fault::Redirect(format!("file://{}", target.display())),
    );
    let r = open_manifest(
        &env.loc("entry.m3u8"),
        &env.resolver,
        &AtomicBool::new(false),
    );
    assert!(r.is_err(), "redirection vers file: suivie");
}

/// I1 : même règle quand le serveur refuse `HEAD` (lecture entière par `GET`, redirection
/// suivie) : la base est l'URL finale du `GET`.
#[ma_trace::covers("NET.HTTP.03")]
#[test]
fn final_url_of_a_get_without_head_is_the_base() {
    let env = env(&HlsSpec::new("ts_ref", 1, 3));
    let root = env.fx.dir();
    std::fs::create_dir_all(root.join("cdn")).unwrap();
    std::fs::rename(root.join("master.m3u8"), root.join("cdn/master.m3u8")).unwrap();
    std::fs::rename(root.join("v0"), root.join("cdn/v0")).unwrap();
    env.server
        .fault("/master.m3u8", Fault::Redirect("/cdn/master.m3u8".into()));
    env.server.fault("/cdn/master.m3u8", Fault::NoHead);
    let m = env.manifest();
    assert!(m.variants[0].error.is_none(), "{:?}", m.variants[0].error);
    assert_eq!(m.variants[0].segments, 3);
}
