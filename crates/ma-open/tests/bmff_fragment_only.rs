//! Fragment fMP4 seul (`.m4s` sans son segment d'initialisation, M8b Tâche 16, MP4.FRAG.01) :
//! ouvert sans image (boîtes, fragments, événements, message `mp4-fragment-no-init`), puis
//! rouvert avec un init désigné (`Registry::open_with_init`) comme une variante d'un seul
//! segment ; init incompatible refusé sans rien ouvrir ; règle d'origine (Ruling 11 de M8a) ;
//! init suggéré dans le dossier du fragment.

// Rangs et tailles de tests bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_bmff::{Limits, read_tree};
use ma_core::{Param, Severity};
use ma_io::{IoError, NetErrorKind};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::NetResolver;
use ma_open::{
    BmffKind, BmffMedia, BmffReader, FormatKind, FsResolver, InitMismatch, Input, Location,
    MediaFile, OpenError, Registry, Resolver, VariantInput, suggest_init,
};
use ma_store::{MessageFilter, PageFrom, ReadLane, StoreOptions, StoredMessage, Workspace};
use ma_testkit::http::TestServer;
use ma_testkit::{corpus_annex, corpus_file};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(60);
/// Images du segment gardé par `frag_lone` (images 100 à 149 de `mp4_h264_aac`).
const FIRST: u32 = 100;
const FRAMES: u32 = 50;

fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(t0.elapsed() < WAIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn lone() -> BmffMedia {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let input = Input::open(
        Location::File(corpus_file("frag_lone")),
        Arc::new(FsResolver),
    )
    .unwrap();
    let store = ws.create_store(StoreOptions::default()).unwrap();
    BmffReader::default().open_media(input, store).unwrap()
}

/// Entrée d'une ouverture avec init (résolveur `resolver`).
fn input(ws: &Arc<Workspace>, resolver: Arc<dyn Resolver>) -> VariantInput {
    VariantInput {
        resolver,
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(AtomicBool::new(false)),
        workspace: Arc::clone(ws),
        reconstructed: None,
        dash_indexes: None,
    }
}

fn with_init(init: &Path) -> Result<Box<dyn MediaFile>, OpenError> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    Registry::mvp().open_with_init(
        &Location::File(corpus_file("frag_lone")),
        &Location::File(init.to_path_buf()),
        input(&ws, Arc::new(FsResolver)),
        store,
    )
}

/// Média du MP4 d'origine (`mp4_h264_aac`), indexé.
fn source_mp4() -> Box<dyn MediaFile> {
    let m = Registry::mvp()
        .open(
            Location::File(corpus_file("mp4_h264_aac")),
            Arc::new(FsResolver),
            &Arc::new(Workspace::temporary().unwrap()),
            StoreOptions::default(),
        )
        .unwrap();
    wait_end(&*m).unwrap();
    m
}

#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn lone_m4s_shows_boxes_and_emsg_no_frames() {
    let m = lone();
    assert_eq!(m.format(), FormatKind::Bmff(BmffKind::Fragment));
    wait_end(&m).unwrap();
    // Aucune image ; le fichier s'ouvre quand même.
    assert_eq!(m.videos(), Vec::new());
    assert!(matches!(m.wait_first_frame(), Err(OpenError::NoVideo)));
    assert!(m.opens_without_video());
    // Fragment seul : pistes de ses `tfhd`, init suggéré dans son dossier.
    let only = m.fragment_only().expect("fragment seul");
    assert_eq!(only.tracks, vec![1]);
    let suggested = only.suggested_init.as_ref().expect("un init suggéré");
    assert_eq!(suggested.parent(), corpus_file("frag_lone").parent());
    // Arbre des boîtes des octets servis : styp, 2 emsg, sidx, moof, mdat.
    let len = m.index().progress().bytes_total;
    let mut bytes = vec![0u8; len as usize];
    m.read_bytes(0, &mut bytes).unwrap().unwrap();
    let src: &[u8] = &bytes;
    let tree = read_tree(&src, 0..len, &Limits::default(), &AtomicBool::new(false)).unwrap();
    let kinds: Vec<[u8; 4]> = tree
        .roots
        .iter()
        .map(|&r| tree.nodes[r as usize].header.kind)
        .collect();
    assert_eq!(
        kinds,
        [*b"styp", *b"emsg", *b"emsg", *b"sidx", *b"moof", *b"mdat"]
    );
    // Liste des fragments : un fragment, ses 2 `emsg`, sa piste.
    let rows = m.fragments().rows(0, 10);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].emsg, 2);
    assert_eq!(rows[0].tracks, vec![1]);
    assert_eq!(rows[0].sequence, Some(3));
    assert_eq!(rows[0].samples, FRAMES);
    assert_eq!(rows[0].first_frame, None);
    // Deux événements relevés.
    let events = m.store().events(ReadLane::Query, 1, 10_000, None).unwrap();
    assert_eq!(events.len(), 2, "{events:?}");
    // Message d'absence de l'init.
    let msgs = messages(&m);
    let no_init: Vec<&StoredMessage> = msgs
        .iter()
        .filter(|x| x.id == "mp4-fragment-no-init")
        .collect();
    assert_eq!(no_init.len(), 1, "{msgs:?}");
    assert_eq!(no_init[0].severity, Severity::Info);
    assert!(
        no_init[0]
            .params
            .iter()
            .any(|(n, v)| n == "tracks" && *v == Param::Text("1".to_owned())),
        "{:?}",
        no_init[0].params
    );
    assert!(
        msgs.iter().all(|x| x.severity != Severity::Error),
        "{msgs:?}"
    );
    m.close();
}

#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn designated_init_gives_frames() {
    let m = with_init(&corpus_annex("frag_lone", "frag_lone_init.mp4")).unwrap();
    wait_end(&*m).unwrap();
    assert_eq!(m.format(), FormatKind::Bmff(BmffKind::Fragmented));
    let v = m.videos()[0].id;
    assert_eq!(m.wait_first_frame().unwrap(), v);
    let src = m.source(v).unwrap();
    assert_eq!(src.len(), FRAMES);
    // Mêmes AU (Annex B, jeux insérés compris) que les images 100 à 149 du MP4 d'origine.
    let full = source_mp4();
    let fsrc = full.source(full.videos()[0].id).unwrap();
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for d in 0..FRAMES {
        src.read_au(d, &mut a).unwrap();
        fsrc.read_au(FIRST + d, &mut b).unwrap();
        assert!(a == b, "AU {d}");
        let (ea, eb) = (src.entry(d).unwrap(), fsrc.entry(FIRST + d).unwrap());
        assert_eq!(ea.pres_idx + FIRST, eb.pres_idx, "image {d}");
        assert_eq!(ea.picture, eb.picture, "image {d}");
        assert_eq!(ea.rap, eb.rap, "image {d}");
    }
    // Aucun message d'absence de l'init.
    assert!(
        messages(&*m).iter().all(|x| x.id != "mp4-fragment-no-init"),
        "{:?}",
        messages(&*m)
    );
    m.close();
    full.close();
}

#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn incompatible_init_refused() {
    // Init de `mp4_hevc`, piste renumérotée 2 : la piste 1 du fragment n'y est pas.
    let bad = with_init(&corpus_annex("frag_lone", "frag_lone_bad_init.mp4"));
    assert!(
        matches!(
            bad,
            Err(OpenError::InitIncompatible(InitMismatch::UnknownTrack {
                track: 1
            }))
        ),
        "{:?}",
        bad.err()
    );
    let e = bad.err().unwrap();
    assert_eq!(e.message_id(), "mp4-init-incompatible");
    // Un fichier texte n'est pas un init.
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("init.mp4");
    std::fs::write(&text, "ceci n'est pas un segment d'initialisation\n").unwrap();
    let r = with_init(&text);
    assert!(
        matches!(r, Err(OpenError::InitIncompatible(InitMismatch::NotInit))),
        "{:?}",
        r.err()
    );
    // Fragment seul toujours lisible : rien n'a été fermé ni ouvert à sa place.
    let m = lone();
    wait_end(&m).unwrap();
    assert!(m.fragment_only().is_some());
    m.close();
}

/// Ruling 33 (I1) : un fichier complet (fMP4 à fragments, MP4 plat `faststart`) n'est pas un
/// init, même avec un `moov` en tête qui déclare la piste du fragment.
#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn full_file_as_init_refused() {
    for name in ["fmp4_ref", "mp4_h264_aac"] {
        let r = with_init(&corpus_file(name));
        assert!(
            matches!(r, Err(OpenError::InitIncompatible(InitMismatch::NotInit))),
            "{name} : {:?}",
            r.err()
        );
    }
}

/// Relecture du tour 1 : la seule règle « `mvex` requis » refuse un `moov` sans `mvex` (rien
/// après lui, piste 1 H.264 déclarée).
#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn init_without_mvex_refused() {
    let mut init = std::fs::read(corpus_annex("frag_lone", "frag_lone_init.mp4")).unwrap();
    let at = init.windows(4).position(|w| w == b"mvex").expect("mvex");
    init[at..at + 4].copy_from_slice(b"free");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no_mvex_init.mp4");
    std::fs::write(&path, init).unwrap();
    let r = with_init(&path);
    assert!(
        matches!(r, Err(OpenError::InitIncompatible(InitMismatch::NotInit))),
        "{:?}",
        r.err()
    );
}

/// `bytes` avec chaque `track_ID` de `tkhd` (v0) et de `trex` passé de `from` à `to`.
fn renumber(mut bytes: Vec<u8>, from: u32, to: u32) -> Vec<u8> {
    let mut patched = 0;
    for k in 0..bytes.len().saturating_sub(24) {
        let at = match &bytes[k..k + 4] {
            b"tkhd" if bytes[k + 4] == 0 => k + 16,
            b"tkhd" => k + 24,
            b"trex" => k + 8,
            _ => continue,
        };
        if bytes[at..at + 4] == from.to_be_bytes() {
            bytes[at..at + 4].copy_from_slice(&to.to_be_bytes());
            patched += 1;
        }
    }
    assert_eq!(patched, 2, "tkhd et trex");
    bytes
}

/// Ruling 33 (I2) : init HEVC de même `track_ID` pour un fragment H.264 : refusé.
#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn other_codec_init_refused() {
    let bad = std::fs::read(corpus_annex("frag_lone", "frag_lone_bad_init.mp4")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let hevc = dir.path().join("hevc_init.mp4");
    std::fs::write(&hevc, renumber(bad, 2, 1)).unwrap();
    let r = with_init(&hevc);
    assert!(
        matches!(
            r,
            Err(OpenError::InitIncompatible(InitMismatch::CodecMismatch {
                track: 1
            }))
        ),
        "{:?}",
        r.err()
    );
}

/// Fragment par URL (serveur de test local), init par chemin : refus typé du résolveur, même
/// avec un résolveur qui ouvre les fichiers (règle d'origine, Ruling 11 de M8a).
#[test]
fn remote_fragment_cannot_designate_local_init() {
    let frag = corpus_file("frag_lone");
    let dir = frag.parent().unwrap().to_path_buf();
    let name = frag.file_name().unwrap().to_str().unwrap().to_owned();
    let server = TestServer::start(dir);
    let ws = Arc::new(Workspace::temporary().unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let local: Arc<dyn Resolver> = Arc::new(NetResolver::local(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    let init = corpus_annex("frag_lone", "frag_lone_init.mp4");
    for init in [
        Location::File(init.clone()),
        Location::Url(url::Url::from_file_path(&init).unwrap()),
    ] {
        let store = ws.create_store(StoreOptions::default()).unwrap();
        let r = Registry::mvp().open_with_init(
            &Location::Url(server.url(&name)),
            &init,
            input(&ws, Arc::clone(&local)),
            store,
        );
        assert!(
            matches!(
                r,
                Err(OpenError::Io(IoError::Net {
                    kind: NetErrorKind::Refused,
                    ..
                }))
            ),
            "{init:?} : {:?}",
            r.err()
        );
    }
    // Fragment et init par URL du même serveur : ouvert.
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let m = Registry::mvp()
        .open_with_init(
            &Location::Url(server.url(&name)),
            &Location::Url(server.url("frag_lone_init.mp4")),
            input(&ws, local),
            store,
        )
        .unwrap();
    wait_end(&*m).unwrap();
    assert_eq!(m.source(m.videos()[0].id).unwrap().len(), FRAMES);
    m.close();
}

#[test]
fn suggest_init_in_same_folder() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let frag = d.join("seg-3.m4s");
    std::fs::write(&frag, b"x").unwrap();
    // Aucun candidat.
    std::fs::write(d.join("seg-4.m4s"), b"x").unwrap();
    assert_eq!(suggest_init(&frag), None);
    // `*init*` par ordre alphabétique, `.mp4` ou `.m4s` seulement.
    std::fs::write(d.join("video_init.txt"), b"x").unwrap();
    std::fs::write(d.join("video_init.m4s"), b"x").unwrap();
    std::fs::write(d.join("audio_init.mp4"), b"x").unwrap();
    assert_eq!(suggest_init(&frag), Some(d.join("audio_init.mp4")));
    // Un dossier nommé comme un init n'en est pas un.
    std::fs::create_dir(d.join("a_init.mp4")).unwrap();
    assert_eq!(suggest_init(&frag), Some(d.join("audio_init.mp4")));
    // `init.m4s` passe avant, `init.mp4` avant tout.
    std::fs::write(d.join("init.m4s"), b"x").unwrap();
    assert_eq!(suggest_init(&frag), Some(d.join("init.m4s")));
    std::fs::write(d.join("init.mp4"), b"x").unwrap();
    assert_eq!(suggest_init(&frag), Some(d.join("init.mp4")));
    // Dossier absent : rien.
    assert_eq!(suggest_init(&d.join("absent").join("x.m4s")), None);
}

/// Ruling 33 : d'abord un init qui déclare les pistes du fragment, puis le plus long préfixe de
/// nom commun avec le fragment, puis l'ordre alphabétique.
#[test]
fn suggest_init_prefers_covering_then_prefix() {
    // Corpus : `frag_lone_init.mp4`, pas `frag_lone_bad_init.mp4` (alphabétiquement avant).
    let frag = corpus_file("frag_lone");
    let good = corpus_annex("frag_lone", "frag_lone_init.mp4");
    assert_eq!(suggest_init(&frag), Some(good.clone()));
    let m = lone();
    wait_end(&m).unwrap();
    assert_eq!(
        m.fragment_only().unwrap().suggested_init.as_ref(),
        Some(&good)
    );
    m.close();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let seg = d.join("v1_seg3.m4s");
    std::fs::copy(&frag, &seg).unwrap();
    // Préfixe seul (aucun candidat ne déclare la piste) : `v1_` l'emporte.
    std::fs::write(d.join("a_init.mp4"), b"x").unwrap();
    std::fs::write(d.join("v1_init.mp4"), b"x").unwrap();
    std::fs::write(d.join("init.mp4"), b"x").unwrap();
    assert_eq!(suggest_init(&seg), Some(d.join("v1_init.mp4")));
    // Un init qui déclare la piste passe devant, quel que soit son nom.
    std::fs::copy(&good, d.join("z_init.mp4")).unwrap();
    std::fs::copy(
        corpus_annex("frag_lone", "frag_lone_bad_init.mp4"),
        d.join("v1_seg_init.mp4"),
    )
    .unwrap();
    assert_eq!(suggest_init(&seg), Some(d.join("z_init.mp4")));
}

/// Revue finale (open I1) : un fragment seul de plus de `MAX_SEGMENT_BYTES` ne peut être relu
/// avec son init (segment lu entier) : refus typé avant toute ouverture, sans rien lire de
/// l'init, au lieu d'une session sans image.
#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn oversized_fragment_refused_before_opening() {
    let limit = ma_open::ott::MAX_SEGMENT_BYTES;
    // `frag_lone` suivi d'une `free` qui porte le fichier au-delà de la limite (fichier creux).
    let dir = tempfile::tempdir().unwrap();
    let frag = dir.path().join("big.m4s");
    let mut bytes = std::fs::read(corpus_file("frag_lone")).unwrap();
    let total = limit + 4096;
    let free = total - bytes.len() as u64;
    bytes.extend((free as u32).to_be_bytes());
    bytes.extend(b"free");
    std::fs::write(&frag, &bytes).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&frag)
        .unwrap()
        .set_len(total)
        .unwrap();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let r = Registry::mvp().open_with_init(
        &Location::File(frag.clone()),
        &Location::File(corpus_annex("frag_lone", "frag_lone_init.mp4")),
        input(&ws, Arc::new(FsResolver)),
        store,
    );
    let e = r.err().expect("refusé");
    assert!(
        matches!(
            &e,
            OpenError::InitIncompatible(InitMismatch::FragmentTooLarge { size, limit: l })
                if *size == total && *l == limit
        ),
        "{e:?}"
    );
    assert_eq!(e.message_id(), "mp4-init-incompatible");
    // Juste sous la limite, le même fichier passe le contrôle de taille (refus éventuel pour
    // une autre raison, jamais celle-ci).
    std::fs::OpenOptions::new()
        .write(true)
        .open(&frag)
        .unwrap()
        .set_len(limit)
        .unwrap();
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let r = Registry::mvp().open_with_init(
        &Location::File(frag),
        &Location::File(corpus_annex("frag_lone", "frag_lone_init.mp4")),
        input(&ws, Arc::new(FsResolver)),
        store,
    );
    assert!(
        !matches!(
            r,
            Err(OpenError::InitIncompatible(
                InitMismatch::FragmentTooLarge { .. }
            ))
        ),
        "{:?}",
        r.err()
    );
}
