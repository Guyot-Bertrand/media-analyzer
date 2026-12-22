//! Image décodée et vignettes (SET.VIDEO.01, D5, D14, D15) : tickets, descripteur et pixels,
//! remplacement des demandes, vignettes en demandes proches, pixels gardés, mode de décodage et
//! replis notifiés, réglages vidéo appliqués à chaud, erreurs typées.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    FAKE_TRACK, Lookups, TestEngine, WAIT, engine_custom, engine_with_fake,
    engine_with_fake_factory, engine_with_ffmpeg, fake_file, fake_registry, fake_registry_watching,
    wait_index, wait_state,
};
use ma_core::{AuSource, Codec};
use ma_decode::fake::{FakeFactory, FakeSource};
use ma_decode::{
    DecodeError, DecodeMode, Decoder, DecoderFactory, DecoderStats, ModePref, PixelLayout, Planes,
    Received, Rect, Size, Viewport,
};
use ma_engine::api::{
    ApiError, ColorMatrixName, DecodeModeName, DecodeNotice, Event, FrameDescriptor, FrameIndex,
    FrameOutcome, FramePixels, FrameRequest, FrameTicket, HwDecode, IoKind, MAX_PAGE,
    PixelLayoutName, Reply, ReportFilter, ReportFrom, RequestField, SessionId, SessionState,
    UnsupportedReason, ViewRect,
};
use ma_engine::{QUERY_BUDGET, RETIRE_WAIT, THUMB_KEEP, TestHooks};
use ma_io::{IoError, ReadAt};
use ma_open::{BackgroundReader, FsResolver, OpenOptions};
use ma_testkit::{corpus_file, read_frame_code};

/// Ouvre `path`, attend `Ready` puis la fin de l'indexation ; rend la session et la piste montrée.
fn open_indexed(t: &TestEngine, path: &Path) -> (SessionId, u32) {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    let video = t
        .session()
        .file
        .and_then(|f| f.video)
        .expect("piste montrée");
    (s, video)
}

/// Source factice ouverte et indexée.
fn open_fake(t: &TestEngine, src: &FakeSource) -> SessionId {
    let (s, video) = open_indexed(t, &fake_file(t.files.path(), src));
    assert_eq!(video, FAKE_TRACK);
    s
}

fn req(video: u32, pres_idx: u32, out: (u32, u32)) -> FrameRequest {
    FrameRequest {
        video,
        pres_idx,
        region: None,
        out_width: out.0,
        out_height: out.1,
    }
}

fn request(t: &TestEngine, s: SessionId, r: FrameRequest) -> FrameTicket {
    let a = t.request_frame(s, r).expect("demande d'image");
    assert_eq!(a.session, s);
    a.value
}

/// Lit les événements jusqu'à l'issue de `ticket` ; les issues des autres tickets vont dans
/// `seen`.
fn outcome_of(
    t: &TestEngine,
    ticket: FrameTicket,
    seen: &mut HashMap<FrameTicket, FrameOutcome>,
) -> FrameOutcome {
    if let Some(o) = seen.get(&ticket) {
        return o.clone();
    }
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e =
            t.rx.recv_timeout(left)
                .unwrap_or_else(|| panic!("pas d'issue du ticket {ticket:?} en {WAIT:?}"));
        if let Event::Frame {
            ticket: got,
            outcome,
            ..
        } = e
        {
            assert!(
                seen.insert(got, outcome.clone()).is_none(),
                "deux issues pour {got:?}"
            );
            if got == ticket {
                return outcome;
            }
        }
    }
}

fn ready(o: FrameOutcome) -> FrameDescriptor {
    match o {
        FrameOutcome::Ready { descriptor } => descriptor,
        FrameOutcome::Failed { error } => panic!("image en échec : {error:?}"),
    }
}

fn failed(o: FrameOutcome) -> ApiError {
    match o {
        FrameOutcome::Failed { error } => error,
        FrameOutcome::Ready { descriptor } => panic!("échec attendu : {descriptor:?}"),
    }
}

/// Image de `pres` attendue par son événement.
fn frame(t: &TestEngine, s: SessionId, r: FrameRequest) -> (FrameTicket, FrameDescriptor) {
    let ticket = request(t, s, r);
    let d = ready(outcome_of(t, ticket, &mut HashMap::new()));
    (ticket, d)
}

fn pixels(t: &TestEngine, s: SessionId, ticket: FrameTicket) -> Option<Arc<FramePixels>> {
    t.frame_pixels(s, ticket).expect("pixels")
}

/// Numéro incrusté par le décodeur factice (4 premiers octets de la luma).
fn fake_oracle(p: &FramePixels) -> u32 {
    let head = p.planes()[0][..4].try_into().expect("4 octets");
    u32::from_le_bytes(head)
}

/// Plans d'une image rendue, pour `read_frame_code`.
fn planes(d: &FrameDescriptor, p: &FramePixels) -> Planes {
    let layout = match d.layout {
        PixelLayoutName::Planar8 => PixelLayout::Planar8,
        PixelLayoutName::Planar10 => PixelLayout::Planar10,
        PixelLayoutName::SemiPlanar8 => PixelLayout::SemiPlanar8,
        PixelLayoutName::SemiPlanar10 => PixelLayout::SemiPlanar10,
    };
    Planes {
        layout,
        size: Size {
            w: d.out_width,
            h: d.out_height,
        },
        planes: p.planes().to_vec(),
        strides: d.planes.iter().map(|pl| pl.stride).collect(),
    }
}

/// Numéro incrusté d'une image du corpus rendue entière.
fn corpus_code(t: &TestEngine, s: SessionId, ticket: FrameTicket, d: &FrameDescriptor) -> u32 {
    let p = pixels(t, s, ticket).expect("pixels gardés");
    let region = Rect {
        x: d.region.x,
        y: d.region.y,
        w: d.region.width,
        h: d.region.height,
    };
    let full = Size {
        w: d.full_width,
        h: d.full_height,
    };
    read_frame_code(&planes(d, &p), region, full).expect("numéro incrusté")
}

/// Attend un événement qui vérifie `f`, au plus `WAIT`.
fn wait_event(t: &TestEngine, what: &str, mut f: impl FnMut(&Event) -> bool) -> Event {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e =
            t.rx.recv_timeout(left)
                .unwrap_or_else(|| panic!("pas de {what} en {WAIT:?}"));
        if f(&e) {
            return e;
        }
    }
}

/// Générateur pseudo-aléatoire déterministe.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(n)).unwrap()
    }
}

const OUT: (u32, u32) = (128, 72);

#[test]
fn frame_arrives_as_an_event_with_a_descriptor_and_pixels() {
    let src = FakeSource::closed_gops(8, 25, 2);
    let t = engine_with_fake(&src, false);
    let s = open_fake(&t, &src);
    let started = Instant::now();
    let answer = t
        .request_frame(s, req(FAKE_TRACK, 37, OUT))
        .expect("demande");
    let took = started.elapsed();
    assert!(took < Duration::from_millis(10), "request_frame : {took:?}");
    assert_eq!(answer.session, s);
    let ticket = answer.value;
    let d = ready(outcome_of(&t, ticket, &mut HashMap::new()));
    assert_eq!((d.ticket, d.video, d.pres_idx), (ticket, FAKE_TRACK, 37));
    assert_eq!(Some(d.decode_idx), src.decode_idx_of(37));
    assert_eq!((d.out_width, d.out_height), OUT);
    assert_eq!((d.full_width, d.full_height), (1280, 720));
    assert_eq!(
        d.region,
        ViewRect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720
        }
    );
    let kept = pixels(&t, s, ticket).expect("pixels gardés");
    assert_eq!(fake_oracle(&kept), 37);
    assert_eq!(d.byte_len, d.planes.iter().map(|pl| pl.len).sum::<u64>());
    assert_eq!(d.byte_len, kept.byte_len() as u64);
    let mut offset = 0;
    for (pl, bytes) in d.planes.iter().zip(kept.planes()) {
        assert_eq!((pl.offset, pl.len), (offset, bytes.len() as u64));
        offset += pl.len;
    }
    // Relu par `wait_frame`, sans attendre.
    let again = t
        .wait_frame(s, ticket, Duration::from_secs(1))
        .expect("issue");
    assert_eq!((again.session, again.value), (s, Some(d)));
}

#[test]
fn descriptor_never_names_another_picture() {
    let src = FakeSource::closed_gops(40, 25, 2);
    let factory = FakeFactory {
        au_delay: Duration::from_micros(200),
        ..FakeFactory::new(&src)
    };
    let t = engine_with_fake_factory(factory);
    let s = open_fake(&t, &src);
    let mut rng = Lcg(7);
    let mut asked = HashMap::new();
    let mut replaced = Vec::new();
    let mut seen = HashMap::new();
    let mut checked = 0;
    for _ in 0..500 {
        let pres = rng.next(src.len());
        let ticket = request(&t, s, req(FAKE_TRACK, pres, OUT));
        asked.insert(ticket, pres);
        if rng.next(2) == 0 {
            // Remplacée par la suivante, sans attendre.
            replaced.push(ticket);
            continue;
        }
        if let FrameOutcome::Ready { descriptor } = outcome_of(&t, ticket, &mut seen) {
            assert_eq!(descriptor.pres_idx, pres);
            let p = pixels(&t, s, ticket).expect("pixels de la dernière image");
            assert_eq!(fake_oracle(&p), pres, "pixels du ticket {ticket:?}");
            checked += 1;
        }
    }
    for &ticket in asked.keys() {
        outcome_of(&t, ticket, &mut seen);
    }
    assert!(checked > 200, "{checked} images vérifiées");
    for (ticket, outcome) in &seen {
        if let FrameOutcome::Ready { descriptor } = outcome {
            assert_eq!(descriptor.pres_idx, asked[ticket], "ticket {ticket:?}");
            assert_eq!(descriptor.ticket, *ticket);
        }
    }
    // Une remplacée finie avant son remplacement a pu rendre son image (vérifiée ci-dessus) ;
    // sinon elle est `Cancelled`.
    let cancelled = replaced
        .iter()
        .filter(|t| match &seen[*t] {
            FrameOutcome::Failed { error } => {
                assert_eq!(*error, ApiError::Cancelled, "remplacée {t:?}");
                true
            }
            FrameOutcome::Ready { .. } => false,
        })
        .count();
    assert!(
        cancelled * 2 > replaced.len(),
        "{cancelled} annulées sur {} remplacées",
        replaced.len()
    );
}

/// Décodage par la fabrique `FFmpeg` réelle (matériel si disponible) : c'est le réglage qui force
/// le logiciel.
fn engine_with_real_ffmpeg() -> TestEngine {
    engine_custom(
        Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        Arc::new(FsResolver),
        ma_engine::TestHooks::default(),
    )
}

/// Les trois vidéos de `mpts_3prog` sont distinctes : la vidéo du programme `p` porte le numéro
/// décalé du manifeste (`code_offsets`), et chacune montre ses propres images.
#[ma_trace::covers("STRUCT.TREE.05")]
#[test]
fn each_program_of_mpts_3prog_shows_its_own_pictures() {
    let t = engine_with_real_ffmpeg();
    let m = ma_testkit::manifest("mpts_3prog");
    let (s, _) = open_indexed(&t, &corpus_file("mpts_3prog"));
    let mut videos = t.session().file.expect("fichier").videos;
    videos.sort_by_key(|v| v.program);
    assert_eq!(
        videos.iter().map(|v| v.program).collect::<Vec<_>>(),
        [Some(1), Some(2), Some(3)]
    );
    for (k, v) in videos.iter().enumerate() {
        for pres in [0, m.frames - 1] {
            let (ticket, d) = frame(&t, s, req(v.video, pres, (640, 360)));
            assert_eq!(
                corpus_code(&t, s, ticket, &d),
                (pres + m.code_offset(k)) % m.code_modulo,
                "programme {:?}, image {pres}",
                v.program
            );
        }
    }
}

#[ma_trace::covers("SET.VIDEO.01")]
#[test]
fn hardware_decoding_disabled_gives_software_and_correct_pictures() {
    let t = engine_with_real_ffmpeg();
    let mut settings = t.settings();
    settings.video.hw_decode = HwDecode::Off;
    t.set_settings(settings).expect("réglages");
    let (s, video) = open_indexed(&t, &corpus_file("h264_720p_closed"));
    assert_eq!(
        t.decode_mode(s).expect("mode").value,
        DecodeModeName::Unknown
    );
    for pres in [0, 37, 249] {
        let (ticket, d) = frame(&t, s, req(video, pres, (640, 360)));
        assert_eq!(d.mode, DecodeModeName::Software, "image {pres}");
        assert_eq!(corpus_code(&t, s, ticket, &d), pres, "image {pres}");
        assert_eq!(
            t.decode_mode(s).expect("mode").value,
            DecodeModeName::Software
        );
    }
}

#[test]
fn changing_hw_decode_applies_without_reopening() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let t = engine_with_fake(&src, true);
    let s = open_fake(&t, &src);
    let (_, d) = frame(&t, s, req(FAKE_TRACK, 10, OUT));
    assert_eq!(d.mode, DecodeModeName::Hardware);
    wait_event(&t, "DecodeMode { Hardware }", |e| {
        matches!(
            e,
            Event::DecodeMode {
                mode: DecodeModeName::Hardware,
                ..
            }
        )
    });
    let mut settings = t.settings();
    settings.video.hw_decode = HwDecode::Off;
    t.set_settings(settings).expect("réglages");
    let e = wait_event(&t, "DecodeMode { Software }", |e| {
        matches!(
            e,
            Event::DecodeMode {
                mode: DecodeModeName::Software,
                ..
            }
        )
    });
    assert_eq!(
        e,
        Event::DecodeMode {
            session: s,
            video: FAKE_TRACK,
            mode: DecodeModeName::Software
        }
    );
    assert_eq!(t.session().session, Some(s));
    assert_eq!(t.session().state, SessionState::Ready);
    let (ticket, d) = frame(&t, s, req(FAKE_TRACK, 61, OUT));
    assert_eq!((d.pres_idx, d.mode), (61, DecodeModeName::Software));
    assert_eq!(fake_oracle(&pixels(&t, s, ticket).expect("pixels")), 61);
    assert_eq!(
        t.decode_mode(s).expect("mode").value,
        DecodeModeName::Software
    );
}

/// D14 : `jump_gops` étend la fenêtre préchargée autour d'une demande de la vue. Ce test vérifie
/// la fenêtre (images prêtes, servies par le cache sans décodage), pas des pas successifs de la
/// vue : ceux-là recentrent le préchargement, dont les décodages peuvent évincer des images de la
/// fenêtre (écart reporté à la Tâche 21).
#[test]
fn jump_gops_extends_the_prefetched_window() {
    let src = FakeSource::closed_gops(20, 25, 2);
    let t = engine_with_fake(&src, false);
    let mut settings = t.settings();
    settings.video.jump_gops = 3;
    t.set_settings(settings).expect("réglages");
    let s = open_fake(&t, &src);
    let center = 100;
    frame(&t, s, req(FAKE_TRACK, center, OUT));
    // Préchargement fini : 8 × 3 images après le centre, 8 avant (attendu sans sommeil fixe).
    let deadline = Instant::now() + Duration::from_secs(5);
    let before = loop {
        if let Some((stats, ready)) = t.test_frame_stats(s)
            && ready.center == center
            && (ready.ahead_ready, ready.behind_ready) == (24, 8)
        {
            break stats;
        }
        assert!(Instant::now() < deadline, "préchargement inachevé");
        std::thread::sleep(Duration::from_millis(5));
    };
    // Les 24 images suivantes, demandées sans déplacer le centre (demandes proches, même
    // viewport que la vue), sont servies par le cache, sans aucune AU décodée. Des demandes de
    // la vue déplaceraient le centre : le préchargement du nouveau centre convertit des images au
    // delà, qui peuvent évincer les plus anciennes du cache.
    let pres: Vec<u32> = (center + 1..=center + 24).collect();
    let tickets = t
        .request_thumbnails(s, FAKE_TRACK, pres.clone(), OUT.0, OUT.1)
        .expect("demandes")
        .value
        .tickets;
    let mut seen = HashMap::new();
    for (ticket, p) in tickets.iter().zip(&pres) {
        assert_eq!(ready(outcome_of(&t, *ticket, &mut seen)).pres_idx, *p);
    }
    let (after, _) = t.test_frame_stats(s).expect("compteurs");
    assert_eq!(after.cache_hits - before.cache_hits, 24);
    assert_eq!(after.aus_sent, before.aus_sent, "AU décodées");
}

/// Lecteur en mémoire, pour passer une lecture par la barrière du moteur.
struct Bytes(Vec<u8>);

impl ReadAt for Bytes {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let start = usize::try_from(offset).expect("décalage").min(self.0.len());
        let n = buf.len().min(self.0.len() - start);
        buf[..n].copy_from_slice(&self.0[start..start + n]);
        Ok(n)
    }
}

/// D5 en décodage matériel aussi (mesure de D8, Tâche 21 de M5) : pendant une navigation, une
/// lecture de fond attend à la barrière du moteur (au plus `MAX_YIELD`) ; hors navigation, elle
/// passe sans attendre.
#[test]
fn background_reads_yield_to_navigation_in_hardware_too() {
    let src = FakeSource::closed_gops(60, 25, 2);
    let factory = FakeFactory {
        hw_available: true,
        au_delay: Duration::from_millis(2),
        ..FakeFactory::new(&src)
    };
    let gate: Arc<Mutex<Option<BackgroundReader>>> = Arc::default();
    let registry = fake_registry(&src);
    let seen = Arc::clone(&gate);
    let t = engine_custom(
        Arc::new(factory),
        Arc::new(FsResolver),
        TestHooks {
            registry: Some(Arc::new(move |o: OpenOptions| {
                *seen.lock().expect("barrière") = o.background_reader.clone();
                registry(o)
            })),
            ..TestHooks::default()
        },
    );
    let s = open_fake(&t, &src);
    let (_, d) = frame(&t, s, req(FAKE_TRACK, 0, OUT));
    assert_eq!(d.mode, DecodeModeName::Hardware);
    let wrap = gate
        .lock()
        .expect("barrière")
        .clone()
        .expect("lecteur de fond");
    let reader = wrap(Arc::new(Bytes((0..10).collect())));
    let mut buf = [0_u8; 4];
    let timed_read = |buf: &mut [u8]| {
        let start = Instant::now();
        assert_eq!(reader.read_at(3, buf).expect("lecture"), 4);
        start.elapsed()
    };
    // Hors navigation (au-delà de `NAV_HOLD` après la dernière image servie) : rien n'attend.
    std::thread::sleep(Duration::from_millis(300));
    let idle = timed_read(&mut buf);
    assert!(
        idle < Duration::from_millis(20),
        "hors navigation : {idle:?}"
    );
    // Une demande d'image en attente : la lecture attend à la barrière, bornée.
    let ticket = request(&t, s, req(FAKE_TRACK, 1_212, OUT));
    let held = timed_read(&mut buf);
    assert_eq!(buf, [3, 4, 5, 6]);
    assert!(
        (Duration::from_millis(90)..Duration::from_millis(250)).contains(&held),
        "matériel en navigation : {held:?}"
    );
    let d = ready(outcome_of(&t, ticket, &mut HashMap::new()));
    assert_eq!((d.pres_idx, d.mode), (1_212, DecodeModeName::Hardware));
}

#[test]
fn thumbnails_do_not_delay_the_view() {
    let src = FakeSource::closed_gops(60, 25, 2);
    let factory = FakeFactory {
        au_delay: Duration::from_millis(5),
        ..FakeFactory::new(&src)
    };
    let t = engine_with_fake_factory(factory);
    let s = open_fake(&t, &src);
    let pres: Vec<u32> = (0..200).map(|i| i * 7).collect();
    let thumbs = t
        .request_thumbnails(s, FAKE_TRACK, pres.clone(), 64, 36)
        .expect("vignettes");
    assert_eq!(thumbs.session, s);
    assert_eq!(thumbs.value.tickets.len(), 200);
    let view = request(&t, s, req(FAKE_TRACK, 1_212, OUT));
    let mut seen = HashMap::new();
    let d = ready(outcome_of(&t, view, &mut seen));
    assert_eq!(d.pres_idx, 1_212);
    let before_view = seen
        .values()
        .filter(|o| matches!(o, FrameOutcome::Ready { .. }))
        .count();
    assert!(before_view < 20, "{before_view} vignettes avant la vue");

    // Nouvel ensemble : les 10 premières restent, les autres sont abandonnées.
    let mut next: Vec<u32> = pres[..10].to_vec();
    next.extend([1_401, 1_402, 1_403]);
    let again = t
        .request_thumbnails(s, FAKE_TRACK, next.clone(), 64, 36)
        .expect("vignettes")
        .value
        .tickets;
    assert_eq!(again[..10], thumbs.value.tickets[..10], "tickets repris");
    for ticket in &again {
        outcome_of(&t, *ticket, &mut seen);
    }
    for (i, ticket) in thumbs.value.tickets.iter().enumerate() {
        let o = outcome_of(&t, *ticket, &mut seen);
        if let FrameOutcome::Ready { descriptor } = &o {
            assert_eq!(descriptor.pres_idx, pres[i]);
        } else if i >= 10 {
            assert_eq!(failed(o), ApiError::Cancelled, "vignette {}", pres[i]);
        }
    }
    let dropped = thumbs.value.tickets[10..]
        .iter()
        .filter(|t| matches!(seen[*t], FrameOutcome::Failed { .. }))
        .count();
    assert!(dropped > 100, "{dropped} vignettes abandonnées");
    for (ticket, p) in again.iter().zip(&next) {
        let d = ready(seen[ticket].clone());
        assert_eq!(d.pres_idx, *p);
        assert_eq!(fake_oracle(&pixels(&t, s, *ticket).expect("pixels")), *p);
    }
}

#[test]
fn pixels_are_kept_for_the_last_tickets_only() {
    let src = FakeSource::closed_gops(16, 25, 2);
    let t = engine_with_fake(&src, false);
    let s = open_fake(&t, &src);
    let views: Vec<FrameTicket> = [5, 50, 105]
        .into_iter()
        .map(|p| frame(&t, s, req(FAKE_TRACK, p, OUT)).0)
        .collect();
    assert!(pixels(&t, s, views[0]).is_none(), "1re image de la vue");
    assert_eq!(fake_oracle(&pixels(&t, s, views[1]).expect("2e")), 50);
    assert_eq!(fake_oracle(&pixels(&t, s, views[2]).expect("3e")), 105);

    let thumbs = t
        .request_thumbnails(s, FAKE_TRACK, (0..300).collect(), 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    let mut seen = HashMap::new();
    for ticket in &thumbs {
        ready(outcome_of(&t, *ticket, &mut seen));
    }
    let kept: Vec<usize> = thumbs
        .iter()
        .enumerate()
        .filter(|(_, ticket)| pixels(&t, s, **ticket).is_some())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(kept.len(), THUMB_KEEP);
    for i in kept {
        let p = pixels(&t, s, thumbs[i]).expect("gardée");
        assert_eq!(fake_oracle(&p), u32::try_from(i).unwrap());
    }
    // Une vignette gardée redemandée garde son ticket, et son issue est rendue à nouveau.
    let kept_ticket = thumbs[299];
    let again = t
        .request_thumbnails(s, FAKE_TRACK, vec![299], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    assert_eq!(again, vec![kept_ticket]);
    let e = wait_event(
        &t,
        "issue rendue à nouveau",
        |e| matches!(e, Event::Frame { ticket, .. } if *ticket == kept_ticket),
    );
    let Event::Frame { outcome, .. } = e else {
        unreachable!()
    };
    assert_eq!(ready(outcome).pres_idx, 299);
}

/// Copie de `name` dans le dossier du test.
fn copy_of(t: &TestEngine, name: &str) -> PathBuf {
    let path = t.files.path().join("copie.ts");
    std::fs::copy(corpus_file(name), &path).expect("copie");
    path
}

/// Review Focus 5 : fichier tronqué pendant la session.
#[test]
fn file_truncated_while_open_gives_a_typed_error_and_the_session_survives() {
    let t = engine_with_ffmpeg();
    let path = copy_of(&t, "ts_ref");
    let (s, video) = open_indexed(&t, &path);
    let frames = t
        .session()
        .file
        .and_then(|f| f.videos.into_iter().find(|v| v.video == video))
        .expect("piste")
        .published;
    let (_, d) = frame(&t, s, req(video, 3, (320, 180)));
    assert_eq!(d.pres_idx, 3);
    let size = std::fs::metadata(&path).expect("taille").len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("ouverture")
        .set_len(size / 2)
        .expect("troncature");
    // Demande lointaine : au-delà de la coupure, hors du cache de blocs.
    let far = request(&t, s, req(video, frames - 5, (320, 180)));
    assert_eq!(
        failed(outcome_of(&t, far, &mut HashMap::new())),
        ApiError::Io {
            kind: IoKind::Truncated,
            net: None
        }
    );
    let info = t.session();
    assert_eq!((info.session, info.state), (Some(s), SessionState::Ready));
    match t.structure(s).expect("structure") {
        Reply::Ready { session, .. } | Reply::Deferred { session, .. } => assert_eq!(session, s),
    }
    match t
        .report_page(s, ReportFilter::default(), ReportFrom::Start, MAX_PAGE)
        .expect("rapport")
    {
        Reply::Ready { session, .. } | Reply::Deferred { session, .. } => assert_eq!(session, s),
    }
    // Contenu remplacé par un autre de même taille (même fichier ouvert, date changée).
    let mut other = std::fs::read(corpus_file("ts_ref")).expect("lecture");
    other.reverse();
    std::fs::write(&path, &other).expect("réécriture");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("ouverture")
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .expect("date");
    // La 1re issue qui n'est pas une image (la revalidation n'a pas lieu à chaque lecture) est
    // `Modified`.
    let mut seen = HashMap::new();
    let first_error = (0..frames).step_by(7).find_map(|p| {
        let ticket = request(&t, s, req(video, p, (320, 180)));
        match outcome_of(&t, ticket, &mut seen) {
            FrameOutcome::Ready { .. } => None,
            FrameOutcome::Failed { error } => Some(error),
        }
    });
    assert_eq!(
        first_error,
        Some(ApiError::Io {
            kind: IoKind::Modified,
            net: None
        })
    );
    assert_eq!(t.session().state, SessionState::Ready);
}

#[test]
fn software_fallback_is_notified_once() {
    let src = FakeSource::closed_gops(8, 25, 2);
    let factory = FakeFactory {
        hw_available: true,
        hw_fail_after_receives: Some(5),
        ..FakeFactory::new(&src)
    };
    let t = engine_with_fake_factory(factory);
    let s = open_fake(&t, &src);
    let mut fallbacks = Vec::new();
    let mut software = false;
    for pres in [30, 60, 90, 120] {
        let ticket = request(&t, s, req(FAKE_TRACK, pres, OUT));
        loop {
            match t.rx.recv_timeout(WAIT).expect("événement") {
                Event::Decode {
                    session,
                    video,
                    notice: notice @ DecodeNotice::FellBackToSoftware { .. },
                } => {
                    assert_eq!((session, video), (s, FAKE_TRACK));
                    fallbacks.push(notice);
                }
                Event::DecodeMode { mode, .. } => software = mode == DecodeModeName::Software,
                Event::Frame {
                    ticket: got,
                    outcome,
                    ..
                } if got == ticket => {
                    assert_eq!(ready(outcome).pres_idx, pres);
                    break;
                }
                _ => {}
            }
        }
    }
    if !software {
        wait_event(&t, "DecodeMode { Software }", |e| {
            matches!(
                e,
                Event::DecodeMode {
                    mode: DecodeModeName::Software,
                    ..
                }
            )
        });
    }
    assert_eq!(fallbacks.len(), 1, "{fallbacks:?}");
    let DecodeNotice::FellBackToSoftware { reason, .. } = &fallbacks[0] else {
        unreachable!()
    };
    assert_eq!(reason.id, "decode-fallback");
    assert_eq!(reason.params.len(), 1);
    assert_eq!(reason.params[0].0, "detail");
    assert_eq!(
        t.decode_mode(s).expect("mode").value,
        DecodeModeName::Software
    );
}

#[test]
fn wait_frame_never_waits_beyond_the_budget() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let factory = FakeFactory {
        au_delay: Duration::from_millis(50),
        ..FakeFactory::new(&src)
    };
    let t = engine_with_fake_factory(factory);
    let s = open_fake(&t, &src);
    let ticket = request(&t, s, req(FAKE_TRACK, 20, OUT));
    let started = Instant::now();
    let a = t
        .wait_frame(s, ticket, Duration::from_secs(5))
        .expect("attente");
    let took = started.elapsed();
    assert_eq!((a.session, a.value), (s, None));
    assert!(took >= QUERY_BUDGET, "{took:?}");
    assert!(took < Duration::from_millis(100), "wait_frame : {took:?}");
    // L'image lente finie (taille connue), une région hors de l'image est refusée.
    let deadline = Instant::now() + WAIT;
    while t
        .wait_frame(s, ticket, Duration::from_secs(5))
        .expect("attente")
        .value
        .is_none()
    {
        assert!(Instant::now() < deadline);
    }
    let outside = request(
        &t,
        s,
        FrameRequest {
            region: Some(ViewRect {
                x: 5_000,
                y: 5_000,
                width: 100,
                height: 100,
            }),
            ..req(FAKE_TRACK, 21, OUT)
        },
    );
    let err = loop {
        match t.wait_frame(s, outside, Duration::from_secs(5)) {
            Ok(a) => {
                assert!(a.value.is_none());
                assert!(Instant::now() < deadline);
            }
            Err(e) => break e,
        }
    };
    assert_eq!(
        err,
        ApiError::InvalidRequest {
            field: RequestField::Region
        }
    );
    assert_eq!(
        t.wait_frame(s, FrameTicket(u64::MAX), Duration::ZERO),
        Err(ApiError::InvalidRequest {
            field: RequestField::Ticket
        })
    );
}

#[test]
fn size_change_in_the_stream_bounds_the_viewport() {
    let t = engine_with_ffmpeg();
    // ES H.264 brut à deux séquences (corpus) : 10 images en 320 × 240, puis 10 en 160 × 120.
    assert_eq!(
        ma_testkit::manifest("h264_size_change").dims(),
        ma_decode::Size { w: 320, h: 240 }
    );
    let path = ma_testkit::corpus_file("h264_size_change");
    let (s, video) = open_indexed(&t, &path);
    let whole = |w, h| ViewRect {
        x: 0,
        y: 0,
        width: w,
        height: h,
    };
    for pres in [0, 5, 9, 10, 15, 19, 12, 3, 0] {
        let (width, height) = if pres < 10 { (320, 240) } else { (160, 120) };
        let (_, d) = frame(&t, s, req(video, pres, (320, 240)));
        assert_eq!(
            (d.pres_idx, d.full_width, d.full_height),
            (pres, width, height),
            "image {pres}"
        );
        assert_eq!(d.region, whole(width, height), "image {pres}");
        assert_eq!((d.out_width, d.out_height), (width, height), "image {pres}");
        // Région de la 1re séquence demandée sur la 2e : bornée à l'image.
        let r = FrameRequest {
            region: Some(ViewRect {
                x: 100,
                y: 60,
                width: 200,
                height: 160,
            }),
            ..req(video, pres, (200, 160))
        };
        let (_, bounded) = frame(&t, s, r);
        let expected = ViewRect {
            x: 100,
            y: 60,
            width: width.min(300) - 100,
            height: height.min(220) - 60,
        };
        assert_eq!(bounded.region, expected, "région de l'image {pres}");
        assert_eq!(
            (bounded.out_width, bounded.out_height),
            (expected.width, expected.height)
        );
    }
}

/// Couleurs du flux (M7, Tâche 8) : matrice et plage de l'image rendue, déclarées ou en repli
/// (BT.601 jusqu'à 576 lignes, BT.709 au-delà ; plage limitée), au zoom Ajusté comme à 100 %.
#[test]
fn descriptor_carries_the_stream_colors() {
    let t = engine_with_ffmpeg();
    for (name, matrix, full_range) in [
        ("h264_576p_bt601", ColorMatrixName::Bt601, false),
        ("h264_720p_full_range", ColorMatrixName::Bt601, true),
        ("h264_720p_unspecified", ColorMatrixName::Bt709, false),
    ] {
        let (s, video) = open_indexed(&t, &corpus_file(name));
        let dims = ma_testkit::manifest(name).dims();
        for out in [(dims.w, dims.h), (dims.w / 2, dims.h / 2)] {
            for pres in [0, 30] {
                let (_, d) = frame(&t, s, req(video, pres, out));
                assert_eq!(
                    (d.matrix, d.full_range),
                    (matrix, full_range),
                    "{name} {pres} {out:?}"
                );
            }
        }
        t.close(s).unwrap();
    }
}

/// Review Focus 4 : changement de séquence en cours de fichier, les couleurs suivent chaque image
/// (1re séquence sans couleurs déclarées : BT.601 limitée à 240 lignes ; 2e : BT.709 pleine), que
/// l'on commence à l'image 0 ou par la 2e séquence.
#[test]
fn colors_follow_each_sequence() {
    for order in [
        &[0, 9, 10, 19, 12, 3, 0, 15][..],
        &[15, 3, 12, 4, 19, 0][..],
    ] {
        colors_follow_in(order);
    }
}

fn colors_follow_in(order: &[u32]) {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("h264_size_change"));
    for &pres in order {
        let want = if pres < 10 {
            (ColorMatrixName::Bt601, false)
        } else {
            (ColorMatrixName::Bt709, true)
        };
        let (_, d) = frame(&t, s, req(video, pres, (320, 240)));
        assert_eq!((d.matrix, d.full_range), want, "{order:?} : image {pres}");
    }
}

#[test]
fn requests_check_their_arguments() {
    let src = FakeSource::closed_gops(2, 25, 2);
    let t = engine_with_fake(&src, false);
    let s = open_fake(&t, &src);
    let field = |field: RequestField| ApiError::InvalidRequest { field };
    assert_eq!(
        t.request_frame(s, req(FAKE_TRACK, 0, (0, 10))),
        Err(field(RequestField::OutWidth))
    );
    assert_eq!(
        t.request_frame(s, req(FAKE_TRACK, 0, (10, 0))),
        Err(field(RequestField::OutHeight))
    );
    let empty = FrameRequest {
        region: Some(ViewRect {
            x: 0,
            y: 0,
            width: 0,
            height: 4,
        }),
        ..req(FAKE_TRACK, 0, OUT)
    };
    assert_eq!(t.request_frame(s, empty), Err(field(RequestField::Region)));
    assert_eq!(
        t.request_frame(s, req(7, 0, OUT)),
        Err(ApiError::UnknownVideo { video: 7 })
    );
    assert_eq!(
        t.request_thumbnails(s, FAKE_TRACK, vec![0; 513], 8, 8),
        Err(field(RequestField::PresIdx))
    );
    // Image hors du fichier : erreur typée de l'issue.
    let far = request(&t, s, req(FAKE_TRACK, 10_000, OUT));
    assert_eq!(
        failed(outcome_of(&t, far, &mut HashMap::new())),
        ApiError::UnknownFrame {
            video: FAKE_TRACK,
            frame: FrameIndex::Pres { pres_idx: 10_000 },
        }
    );
    // Session fermée : rien n'est rendu pour elle.
    t.close(s).expect("fermeture");
    let closed = ApiError::SessionClosed { session: s };
    assert_eq!(
        t.request_frame(s, req(FAKE_TRACK, 0, OUT)),
        Err(closed.clone())
    );
    assert_eq!(t.decode_mode(s), Err(closed.clone()));
    assert_eq!(t.wait_frame(s, far, Duration::ZERO), Err(closed.clone()));
    assert!(matches!(t.frame_pixels(s, far), Err(e) if e == closed));
}

#[test]
fn repeated_thumbnails_share_one_ticket_and_one_request() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let t = engine_with_fake(&src, false);
    let s = open_fake(&t, &src);
    let tickets = t
        .request_thumbnails(s, FAKE_TRACK, vec![40, 41, 40, 40, 41], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    assert_eq!(tickets.len(), 5);
    assert_eq!(tickets[0], tickets[2]);
    assert_eq!(tickets[0], tickets[3]);
    assert_eq!(tickets[1], tickets[4]);
    assert_ne!(tickets[0], tickets[1]);
    let mut seen = HashMap::new();
    assert_eq!(ready(outcome_of(&t, tickets[0], &mut seen)).pres_idx, 40);
    assert_eq!(ready(outcome_of(&t, tickets[1], &mut seen)).pres_idx, 41);
    // Une seule issue par ticket (`outcome_of` refuse les doublons), et aucune autre.
    no_more_frames(&t);
    // Vignettes gardées, répétées : mêmes tickets, rendues à nouveau une fois chacune.
    let kept = t
        .request_thumbnails(s, FAKE_TRACK, vec![41, 40, 41, 41, 40], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    assert_eq!(
        kept,
        [tickets[1], tickets[0], tickets[1], tickets[1], tickets[0]]
    );
    let mut seen = HashMap::new();
    assert_eq!(ready(outcome_of(&t, tickets[0], &mut seen)).pres_idx, 40);
    assert_eq!(ready(outcome_of(&t, tickets[1], &mut seen)).pres_idx, 41);
    no_more_frames(&t);
}

/// Aucune autre issue n'arrive.
fn no_more_frames(t: &TestEngine) {
    while let Some(e) = t.rx.recv_timeout(Duration::from_millis(200)) {
        if let Event::Frame { ticket, .. } = e {
            panic!("issue de trop pour {ticket:?}");
        }
    }
}

/// Fabrique factice qui panique sur commande : à l'ouverture d'un décodeur (fil `ma-frames`) ou
/// à l'envoi d'une AU (fil `ma-decode` du service d'images) ; `once` : une seule fois, à l'envoi
/// suivant, retenu jusqu'à [`Knobs::release`] (le temps d'envoyer d'autres demandes au service
/// condamné). `refuse` : refuse l'ouverture d'un décodeur (codec non pris en charge), sans
/// paniquer.
struct Panicky {
    inner: FakeFactory,
    knobs: Knobs,
}

/// Commandes de [`Panicky`].
#[derive(Clone, Default)]
struct Knobs {
    on_open: Arc<AtomicBool>,
    on_send: Arc<AtomicBool>,
    once: Arc<AtomicBool>,
    refuse: Arc<AtomicBool>,
    /// Envoi de `once` libéré (il panique alors).
    released: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

impl Knobs {
    /// Libère l'envoi retenu par `once`, qui panique.
    fn release(&self) {
        *self.released.0.lock().unwrap() = true;
        self.released.1.notify_all();
    }
}

impl DecoderFactory for Panicky {
    fn open(&self, codec: Codec, pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        assert!(
            !self.knobs.on_open.load(Ordering::SeqCst),
            "panique simulée à l'ouverture"
        );
        if self.knobs.refuse.load(Ordering::SeqCst) {
            return Err(DecodeError {
                kind: ma_decode::DecodeErrorKind::Unsupported,
                detail: "codec refusé (test)".into(),
            });
        }
        Ok(Box::new(PanickyDecoder {
            inner: self.inner.open(codec, pref)?,
            knobs: self.knobs.clone(),
        }))
    }
}

struct PanickyDecoder {
    inner: Box<dyn Decoder>,
    knobs: Knobs,
}

impl Decoder for PanickyDecoder {
    fn mode(&self) -> DecodeMode {
        self.inner.mode()
    }
    fn latency(&self) -> u32 {
        self.inner.latency()
    }
    fn send(&mut self, pts: i64, au: &[u8]) -> Result<(), DecodeError> {
        if self.knobs.once.swap(false, Ordering::SeqCst) {
            let (lock, cv) = &*self.knobs.released;
            drop(cv.wait_while(lock.lock().unwrap(), |r| !*r).unwrap());
            panic!("panique simulée du service, une fois");
        }
        assert!(
            !self.knobs.on_send.load(Ordering::SeqCst),
            "panique simulée du service"
        );
        self.inner.send(pts, au)
    }
    fn send_eof(&mut self) -> Result<(), DecodeError> {
        self.inner.send_eof()
    }
    fn receive(&mut self, want: &dyn Fn(i64) -> Option<Viewport>) -> Result<Received, DecodeError> {
        self.inner.receive(want)
    }
    fn reset(&mut self) {
        self.inner.reset();
    }
    fn stats(&self) -> DecoderStats {
        self.inner.stats()
    }
}

/// Moteur sur `src` avec la fabrique [`Panicky`] ; rend ses commandes.
fn panicky_engine(src: &FakeSource) -> (TestEngine, Knobs) {
    panicky_engine_watching(src, None)
}

/// [`panicky_engine`], les demandes à `decode_idx_of` de la piste notées dans `lookups`.
fn panicky_engine_watching(src: &FakeSource, lookups: Option<Lookups>) -> (TestEngine, Knobs) {
    let knobs = Knobs::default();
    let t = engine_custom(
        Arc::new(Panicky {
            inner: FakeFactory::new(src),
            knobs: knobs.clone(),
        }),
        Arc::new(FsResolver),
        ma_engine::TestHooks {
            registry: Some(fake_registry_watching(src, lookups)),
            ..ma_engine::TestHooks::default()
        },
    );
    (t, knobs)
}

fn internal() -> ApiError {
    ApiError::Internal {
        message: ma_engine::api::MsgRef {
            id: "api-internal".to_owned(),
            params: Vec::new(),
        },
    }
}

#[test]
fn a_refused_decoder_gives_unavailable_then_a_retry_decodes() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let (t, knobs) = panicky_engine(&src);
    let s = open_fake(&t, &src);
    assert_eq!(
        t.decode_mode(s).expect("mode").value,
        DecodeModeName::Unknown
    );
    // Ouverture refusée : la demande échoue (codec), le mode devient `Unavailable`, signalé.
    knobs.refuse.store(true, Ordering::SeqCst);
    let view = request(&t, s, req(FAKE_TRACK, 10, OUT));
    // Issue de la demande (file) et mode (état fusionné), dans un ordre quelconque.
    let (mut outcome, mut mode) = (None, None);
    let deadline = Instant::now() + WAIT;
    while outcome.is_none() || mode.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        match t.rx.recv_timeout(left) {
            Some(Event::Frame {
                ticket, outcome: o, ..
            }) if ticket == view => outcome = Some(o),
            Some(Event::DecodeMode {
                session, mode: m, ..
            }) if session == s => mode = Some(m),
            Some(_) => {}
            None => panic!("issue {outcome:?} ou mode {mode:?} manquant en {WAIT:?}"),
        }
    }
    assert_eq!(
        outcome.map(failed),
        Some(ApiError::Unsupported {
            reason: UnsupportedReason::Codec
        })
    );
    assert_eq!(mode, Some(DecodeModeName::Unavailable));
    assert_eq!(
        t.decode_mode(s).expect("mode").value,
        DecodeModeName::Unavailable
    );
    // Décodeur accepté à la demande suivante : image rendue, puis mode du nouveau service. Le
    // mode est publié après l'issue de l'image (le nouveau service passe d'abord par `Unknown`,
    // rien encore décodé) : il est attendu, pas lu aussitôt.
    knobs.refuse.store(false, Ordering::SeqCst);
    let (_, d) = frame(&t, s, req(FAKE_TRACK, 10, OUT));
    assert_eq!(d.pres_idx, 10);
    let deadline = Instant::now() + WAIT;
    while t.decode_mode(s).expect("mode").value != d.mode && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(t.decode_mode(s).expect("mode").value, d.mode);
}

#[test]
fn a_dead_frame_service_fails_its_requests_and_is_rebuilt() {
    let src = FakeSource::closed_gops(16, 25, 2);
    let (t, knobs) = panicky_engine(&src);
    let on_send = knobs.on_send;
    let s = open_fake(&t, &src);
    frame(&t, s, req(FAKE_TRACK, 10, OUT));
    // Le fil du service panique à la prochaine AU : vignettes et vue en attente finissent
    // `Internal`, sans être renvoyées au service mort (aucune boucle : toutes finissent).
    on_send.store(true, Ordering::SeqCst);
    let thumbs = t
        .request_thumbnails(s, FAKE_TRACK, vec![200, 250, 300], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    let view = request(&t, s, req(FAKE_TRACK, 350, OUT));
    let mut seen = HashMap::new();
    for ticket in thumbs.iter().chain([&view]) {
        assert_eq!(failed(outcome_of(&t, *ticket, &mut seen)), internal());
    }
    // Service reconstruit à la demande suivante.
    on_send.store(false, Ordering::SeqCst);
    let (ticket, d) = frame(&t, s, req(FAKE_TRACK, 350, OUT));
    assert_eq!(d.pres_idx, 350);
    assert_eq!(fake_oracle(&pixels(&t, s, ticket).expect("pixels")), 350);
    let again = t
        .request_thumbnails(s, FAKE_TRACK, vec![200], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    assert_eq!(ready(outcome_of(&t, again[0], &mut seen)).pres_idx, 200);
}

#[test]
fn a_panic_of_the_frames_thread_fails_pending_requests_and_restarts() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let (t, knobs) = panicky_engine(&src);
    let on_open = knobs.on_open;
    let s = open_fake(&t, &src);
    // Le fil `ma-frames` panique en construisant le service d'images.
    on_open.store(true, Ordering::SeqCst);
    let view = request(&t, s, req(FAKE_TRACK, 10, OUT));
    let thumbs = t
        .request_thumbnails(s, FAKE_TRACK, vec![1, 2, 3], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    let mut seen = HashMap::new();
    for ticket in [&view].into_iter().chain(&thumbs) {
        assert_eq!(failed(outcome_of(&t, *ticket, &mut seen)), internal());
    }
    // Le moteur relance un fil : au plus une demande refusée (celle qui constate la mort).
    on_open.store(false, Ordering::SeqCst);
    let mut outcomes = Vec::new();
    for _ in 0..2 {
        let ticket = request(&t, s, req(FAKE_TRACK, 10, OUT));
        let o = outcome_of(&t, ticket, &mut seen);
        let done = matches!(o, FrameOutcome::Ready { .. });
        outcomes.push(o);
        if done {
            break;
        }
    }
    let last = outcomes.pop().expect("issue");
    assert_eq!(ready(last).pres_idx, 10);
    for o in outcomes {
        assert_eq!(failed(o), internal());
    }
    assert_eq!(t.session().state, SessionState::Ready);
}

/// Attend que le fil `ma-frames` ait cherché l'image `pres` (juste avant de la transmettre au
/// service d'images). Signal valable tant que `Worker::send` (`src/image.rs`) est le seul
/// appelant de `decode_idx_of` pour cette image pendant le test : un autre appelant (navigateur,
/// issue d'une demande) qui la chercherait plus tôt le rendrait faux.
fn wait_lookup(lookups: &Lookups, pres: u32) {
    let deadline = Instant::now() + WAIT;
    while !lookups.lock().unwrap().contains(&pres) {
        assert!(Instant::now() < deadline, "image {pres} jamais transmise");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Mineur de revue de M5 (N1 de la Tâche 14) : sans minutage. Les vignettes et la 1re vue sont
/// transmises au service (vu par `decode_idx_of`) pendant que son fil est retenu dans un envoi ;
/// la 2e vue est demandée ensuite (elle annule la 1re), puis le service panique.
#[test]
fn a_late_close_of_the_dead_service_spares_the_rebuilt_one() {
    let src = FakeSource::closed_gops(16, 25, 2);
    let lookups = Lookups::default();
    let (t, knobs) = panicky_engine_watching(&src, Some(Arc::clone(&lookups)));
    let s = open_fake(&t, &src);
    frame(&t, s, req(FAKE_TRACK, 10, OUT));
    // Le service panique une fois, à son envoi suivant, retenu jusqu'à `release`.
    knobs.once.store(true, Ordering::SeqCst);
    let thumbs = t
        .request_thumbnails(s, FAKE_TRACK, vec![200, 250, 300], 32, 18)
        .expect("vignettes")
        .value
        .tickets;
    wait_lookup(&lookups, 300);
    let first = request(&t, s, req(FAKE_TRACK, 350, OUT));
    // La 1re vue est transmise au service condamné avant que la 2e n'arrive.
    wait_lookup(&lookups, 350);
    let second = request(&t, s, req(FAKE_TRACK, 360, OUT));
    knobs.release();
    let mut seen = HashMap::new();
    assert_eq!(
        failed(outcome_of(&t, first, &mut seen)),
        ApiError::Cancelled
    );
    for ticket in &thumbs {
        assert_eq!(failed(outcome_of(&t, *ticket, &mut seen)), internal());
    }
    // Les canaux du service mort fermés ensuite ne retirent pas le service reconstruit pour la
    // 2e demande : elle finit prête, une seule fois.
    let d = ready(outcome_of(&t, second, &mut seen));
    assert_eq!(d.pres_idx, 360);
    assert_eq!(fake_oracle(&pixels(&t, s, second).expect("pixels")), 360);
    no_more_frames(&t);
}

/// Revue finale de M5 (B5) : une demande d'image en cours quand la session se ferme ne produit
/// plus aucun événement de la session après son `Closed` (ni `Frame`, ni mode de décodage).
#[test]
fn closed_session_gets_no_frame_event() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let factory = FakeFactory {
        au_delay: Duration::from_millis(40),
        ..FakeFactory::new(&src)
    };
    let t = engine_with_fake_factory(factory);
    let s = open_fake(&t, &src);
    let _ticket = request(&t, s, req(FAKE_TRACK, 20, OUT));
    std::thread::sleep(Duration::from_millis(100));
    t.close(s).expect("fermeture");
    let mut closed = false;
    let deadline = Instant::now() + Duration::from_secs(1);
    while let Some(e) =
        t.rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        match e {
            Event::Session {
                session: Some(id),
                state: SessionState::Closed,
                ..
            } if id == s => closed = true,
            Event::Frame { session, .. }
            | Event::DecodeMode { session, .. }
            | Event::Decode { session, .. } => {
                assert!(!(closed && session == s), "événement après Closed : {e:?}");
            }
            _ => {}
        }
    }
    assert!(closed);
}

/// Revue finale de M5 (B8) : un décodeur pendu (5 s par AU) ne retient pas la fermeture du
/// média. Ni l'arrêt du fil `ma-frames` de la session, ni le service d'images remplacé par un
/// changement de réglages (lâché à part) ne font attendre `close_media` : la base de la session
/// est supprimée au plus `FRAMES_STOP + RETIRE_WAIT` après la fermeture, bien avant la fin du
/// décodage.
#[test]
fn hung_decoder_never_delays_closing_the_media() {
    const HUNG: Duration = Duration::from_secs(5);
    let src = FakeSource::closed_gops(4, 25, 2);
    let factory = FakeFactory {
        au_delay: HUNG,
        ..FakeFactory::new(&src)
    };
    let t = engine_with_fake_factory(factory);
    let s = open_fake(&t, &src);
    let store = Arc::clone(t.test_media(s).expect("média").store());
    let _ticket = request(&t, s, req(FAKE_TRACK, 20, OUT));
    // Service reconstruit (D15) pendant que le premier décode : l'ancien est lâché.
    let mut settings = t.settings();
    settings.video.jump_gops = 2;
    t.set_settings(settings).expect("réglages");
    std::thread::sleep(Duration::from_millis(200));
    let closed = Instant::now();
    t.close(s).expect("fermeture");
    let bound = ma_engine::FRAMES_STOP + RETIRE_WAIT + Duration::from_millis(500);
    while !store.is_discarded() {
        assert!(
            closed.elapsed() < bound,
            "base encore là {:?} après la fermeture",
            closed.elapsed()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
